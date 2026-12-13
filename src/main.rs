#![windows_subsystem = "windows"]

//! A tray utility that swaps the desktop wallpaper at sunrise and sunset.

#[cfg(not(windows))]
compile_error!("daynight only supports Windows");

mod autostart;
mod clock;
mod config;
mod date;
mod diagnostics;
mod lifecycle;
mod location;
mod phase_icon;
mod provision;
mod registry;
mod runtime;
mod schedule;
mod solar;
mod state;
mod theme;
mod tray_icon;
mod wallpaper;
mod wide;

fn main() {
    if let Err(error) = runtime::run() {
        diagnostics::log(&format!("fatal: {error}"));
        tray_icon::show_error(&error.to_string());
    }
}
