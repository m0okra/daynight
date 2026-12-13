//! The application state shared between the message loop and its workers.

use std::path::PathBuf;

use crate::clock::{SystemTimeZone, TimeZoneRules};
use crate::config::Config;
use crate::schedule::Phase;
use crate::theme::Theme;

/// What the tray icon and its tooltip currently describe.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Presentation {
    /// The phase the application last applied, if any.
    pub applied: Option<Phase>,
    /// The wallpaper path that belongs to `applied`.
    pub applied_path: Option<PathBuf>,
    /// The next scheduled change as `HH:MM` in local time.
    pub next_change: Option<String>,
    /// Whether the wallpaper follows the Sun automatically.
    pub auto_switch: bool,
    /// Whether the configured coordinates can be used.
    pub location_usable: bool,
    /// Whether the system theme follows the phase.
    pub theme_system: bool,
    /// Whether the application theme follows the phase.
    pub theme_apps: bool,
}

impl Presentation {
    /// Builds the two-line tooltip shown when hovering over the tray icon.
    pub fn tooltip(&self) -> String {
        let phase = match self.applied {
            Some(Phase::Day) => "日间",
            Some(Phase::Night) => "夜间",
            None => "未设置",
        };
        let name = self
            .applied_path
            .as_ref()
            .map(|path| crate::wallpaper::file_name(path))
            .unwrap_or_else(|| "无".to_owned());
        let second = if !self.location_usable {
            "经纬度未配置".to_owned()
        } else if !self.auto_switch {
            "自动切换已关闭".to_owned()
        } else {
            match &self.next_change {
                Some(time) => format!("下次切换 {time}"),
                None => "无日出日落数据".to_owned(),
            }
        };
        format!("{phase} · {name}\n{second}")
    }
}

/// The whole mutable application state, owned by the message-loop thread.
pub struct AppState {
    /// The configuration as last read from or written to disk.
    pub config: Config,
    /// The path of the configuration file.
    pub config_path: PathBuf,
    /// The modification time of the configuration file when it was last read
    /// or written by this process, used to detect outside edits.
    pub config_mtime: Option<std::time::SystemTime>,
    /// The phase this application last applied to the desktop.
    pub applied: Option<Phase>,
    /// The theme this application last wrote, kept apart from `applied` so a
    /// failed theme write is retried without rewriting the wallpaper.
    pub theme_applied: Option<Theme>,
    /// The next scheduled change as a POSIX timestamp.
    pub next_change: Option<i64>,
}

impl AppState {
    /// Creates the state for a freshly loaded configuration.
    pub fn new(config: Config, config_path: PathBuf) -> Self {
        let config_mtime = std::fs::metadata(&config_path)
            .and_then(|metadata| metadata.modified())
            .ok();
        Self {
            config,
            config_path,
            config_mtime,
            applied: None,
            theme_applied: None,
            next_change: None,
        }
    }

    /// Returns the wallpaper path configured for `phase`.
    pub fn wallpaper_for(&self, phase: Phase) -> PathBuf {
        match phase {
            Phase::Day => self.config.wallpaper.day.clone(),
            Phase::Night => self.config.wallpaper.night.clone(),
        }
    }

    /// Returns the modification time of the configuration file on disk.
    pub fn disk_mtime(&self) -> Option<std::time::SystemTime> {
        std::fs::metadata(&self.config_path)
            .and_then(|metadata| metadata.modified())
            .ok()
    }

    /// Returns whether the file changed since this process last touched it.
    pub fn changed_on_disk(&self) -> bool {
        self.disk_mtime() != self.config_mtime
    }

    /// Records the current modification time after this process wrote the file.
    pub fn mark_written(&mut self) {
        self.config_mtime = self.disk_mtime();
    }

    /// Builds the tray presentation from the current state.
    pub fn presentation(&self) -> Presentation {
        Presentation {
            applied: self.applied,
            applied_path: self.applied.map(|phase| self.wallpaper_for(phase)),
            next_change: self.next_change.map(|at| {
                SystemTimeZone::current()
                    .and_then(|zone| {
                        zone.utc_to_local(crate::date::DateTime::from_unix_seconds(at))
                    })
                    .map_or_else(|_| "--:--".to_owned(), |local| local.format_hh_mm())
            }),
            auto_switch: self.config.state.auto_switch,
            location_usable: self.config.location().is_some(),
            theme_system: self.config.theme.system,
            theme_apps: self.config.theme.apps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppState, Presentation};
    use crate::config::Config;
    use crate::schedule::Phase;
    use std::path::PathBuf;

    fn state(auto_switch: bool, location_usable: bool) -> AppState {
        let mut config = Config::default();
        config.state.auto_switch = auto_switch;
        if location_usable {
            config.location.latitude = 32.0;
            config.location.longitude = 119.0;
        }
        // The first run provisions these; the tooltip only shows the names.
        config.wallpaper.day = PathBuf::from(r"C:\Files\daynight\day.png");
        config.wallpaper.night = PathBuf::from(r"C:\Files\daynight\night.png");
        let base = PathBuf::from(r"C:\Files\daynight");
        let config_path = base.join("config.toml");
        AppState::new(config, config_path)
    }

    #[test]
    fn tooltip_shows_the_night_phase_and_the_next_change() {
        let mut app = state(true, true);
        app.applied = Some(Phase::Night);
        app.next_change = Some(1_797_202_500);
        let tooltip = app.presentation().tooltip();
        let mut lines = tooltip.lines();
        assert_eq!(lines.next(), Some("夜间 · night.png"));
        assert!(lines.next().unwrap().starts_with("下次切换 "));
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn tooltip_shows_the_day_phase() {
        let mut app = state(true, true);
        app.applied = Some(Phase::Day);
        app.next_change = Some(1_797_202_500);
        assert!(
            app.presentation()
                .tooltip()
                .starts_with("日间 · day.png\n")
        );
    }

    #[test]
    fn tooltip_reports_a_disabled_auto_switch() {
        let mut app = state(false, true);
        app.applied = Some(Phase::Day);
        app.next_change = Some(1_797_202_500);
        assert_eq!(
            app.presentation().tooltip(),
            "日间 · day.png\n自动切换已关闭"
        );
    }

    #[test]
    fn tooltip_reports_a_missing_location_before_anything_else() {
        let mut app = state(false, false);
        app.applied = Some(Phase::Day);
        assert_eq!(
            app.presentation().tooltip(),
            "日间 · day.png\n经纬度未配置"
        );
    }

    #[test]
    fn tooltip_reports_an_unset_wallpaper() {
        let app = state(true, true);
        assert_eq!(app.presentation().tooltip(), "未设置 · 无\n无日出日落数据");
    }

    #[test]
    fn tooltip_stays_within_the_shell_limit() {
        let mut app = state(true, true);
        app.applied = Some(Phase::Day);
        app.next_change = Some(1_797_202_500);
        let tooltip = app.presentation().tooltip();
        assert!(tooltip.encode_utf16().count() < 128, "{}", tooltip.len());
    }

    #[test]
    fn presentation_matches_the_configuration() {
        let app = state(true, true);
        let presentation: Presentation = app.presentation();
        assert!(presentation.location_usable);
        assert!(presentation.auto_switch);
        assert_eq!(presentation.applied, None);
        assert_eq!(presentation.next_change, None);
    }

    #[test]
    fn presentation_exposes_the_theme_targets() {
        let mut app = state(true, true);
        app.config.theme.system = true;
        let presentation = app.presentation();
        assert!(presentation.theme_system);
        assert!(!presentation.theme_apps);
    }
}
