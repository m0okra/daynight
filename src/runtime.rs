//! The tray application: window, message loop and scheduling.

use std::cell::Cell;
use std::io;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetMessageW, GetWindowLongPtrW, KillTimer, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer,
    SetWindowLongPtrW, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DWMCOLORIZATIONCOLORCHANGED, WM_NCCREATE, WM_POWERBROADCAST, WM_SETTINGCHANGE,
    WM_THEMECHANGED, WM_TIMECHANGE, WM_TIMER, WNDCLASSW,
};

use crate::autostart;
use crate::clock::{SystemTimeZone, now_unix_seconds};
use crate::config::Config;
use crate::diagnostics;
use crate::lifecycle::SingleInstance;
use crate::location::{self, LocationError};
use crate::provision;
use crate::schedule::{self, Phase};
use crate::state::{AppState, Presentation};
use crate::theme::{self, Target, Theme};
use crate::tray_icon::{self, MenuCommand, TrayIcon};
use crate::wallpaper;
use crate::wide;

const WINDOW_CLASS: &str = "DayNightWallpaper.HiddenWindow";
const WINDOW_TITLE: &str = "Day Night Wallpaper";
/// Posted by the positioning worker when it finishes.
const LOCATION_READY: u32 = WM_APP + 2;

const TIMER_SCHEDULE: usize = 1;
/// Never poll more often than this, so a wrong clock cannot spin the CPU.
const MIN_INTERVAL_MS: u32 = 5_000;
/// Never sleep longer than this, so the schedule is recomputed regularly
/// even if a transition was missed.
const MAX_INTERVAL_MS: u32 = 600_000;

/// Everything owned by the message-loop thread.
struct Host {
    window: HWND,
    app: AppState,
    tray: TrayIcon,
    /// Set while a positioning attempt is in flight.
    locating: bool,
    /// Whether the next positioning result should be reported in a dialog.
    report_location_error: bool,
}

/// Starts the tray application and runs until it is asked to quit.
///
/// # Errors
///
/// Returns an error when the instance mutex, the window class or the window
/// cannot be created.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let instance = SingleInstance::acquire()?;
    if instance.already_running() {
        // The documented behaviour is to leave the running copy alone.
        return Ok(());
    }

    let base = executable_directory()?;
    diagnostics::initialise(&base);
    diagnostics::log(&format!(
        "start version={} base={}",
        env!("CARGO_PKG_VERSION"),
        base.display()
    ));

    let config_path = base.join(crate::config::FILE_NAME);
    let (config, config_issue, generated) = load_config(&config_path);
    if let Some(issue) = config_issue {
        diagnostics::log(&issue);
    }
    let mut app = AppState::new(config, config_path);
    app.applied = infer_applied_from_shell(&app);

    // SAFETY: a null module name requests the current executable module.
    let module = unsafe { GetModuleHandleW(ptr::null()) };
    if module.is_null() {
        return Err(io::Error::last_os_error().into());
    }

    let class_name = wide::encode(WINDOW_CLASS);
    let window_title = wide::encode(WINDOW_TITLE);
    let mut host = Box::new(Host {
        window: ptr::null_mut(),
        app,
        tray: TrayIcon::new(ptr::null_mut()),
        locating: false,
        report_location_error: false,
    });
    let host_pointer: *mut Host = &mut *host;

    let window_class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: module,
        hIcon: tray_icon::application_icon(),
        lpszClassName: class_name.as_ptr(),
        ..WNDCLASSW::default()
    };
    // SAFETY: the class record and its string pointers stay valid for the call.
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error().into());
    }

    // SAFETY: the registered class and all string pointers are valid. The
    // window is deliberately not visible and receives the host pointer so the
    // window procedure can reach the application state.
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            module,
            host_pointer.cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    host.window = window;
    host.tray = TrayIcon::new(window);

    let taskbar_message = register_taskbar_created();
    TASKBAR_CREATED.store(taskbar_message, Ordering::Release);

    host.startup(generated);
    refresh_tray(&mut host);

    if let Err(error) = run_message_loop() {
        // The host is freed as this function unwinds, so the window has to go
        // first: its `GWLP_USERDATA` would otherwise point at freed memory
        // while `main` shows the error box.
        // SAFETY: the window is owned by this thread and still alive.
        unsafe { DestroyWindow(host.window) };
        return Err(error.into());
    }
    drop(host);
    drop(instance);
    diagnostics::log("exit normally");
    Ok(())
}

fn executable_directory() -> io::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    executable
        .parent()
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("the executable has no parent directory"))
}

/// Returns the configuration, a message describing how it was obtained, and
/// whether it was generated just now.
fn load_config(path: &std::path::Path) -> (Config, Option<String>, bool) {
    match Config::load(path) {
        Ok(config) => {
            diagnostics::log(&format!(
                "config loaded lat={} lon={} auto={} theme={}/{}",
                config.location.latitude,
                config.location.longitude,
                config.state.auto_switch,
                config.theme.system,
                config.theme.apps
            ));
            (config, None, false)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut config = Config::default();
            // Nothing is configured yet, so seed both entries from the image
            // the desktop is showing before the file is written: the paths the
            // configuration starts with are real ones.
            if let Some(directory) = path.parent() {
                config.wallpaper = provision::wallpapers(directory);
            }
            let issue = match config.save(path) {
                Ok(()) => format!("config created at {}", path.display()),
                Err(error) => format!("cannot create config at {}: {error}", path.display()),
            };
            (config, Some(issue), true)
        }
        Err(error) => {
            let fallback = Config::default();
            (
                fallback,
                Some(format!("config unusable, using defaults: {error}")),
                false,
            )
        }
    }
}

/// Returns the phase whose wallpaper the shell is currently showing.
fn infer_applied_from_shell(app: &AppState) -> Option<Phase> {
    let current = wallpaper::current().ok()?;
    let day = app.config.wallpaper.day.to_string_lossy();
    let night = app.config.wallpaper.night.to_string_lossy();
    if current.eq_ignore_ascii_case(&day) {
        Some(Phase::Day)
    } else if current.eq_ignore_ascii_case(&night) {
        Some(Phase::Night)
    } else {
        None
    }
}

/// Registered by the shell when it restarts, so the icon can be re-added.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// A positioning result that arrived while a modal loop was running.
    static PARKED_LOCATION: Cell<Option<LPARAM>> = const { Cell::new(None) };
}

fn register_taskbar_created() -> u32 {
    let name = wide::encode("TaskbarCreated");
    // SAFETY: the message name is null-terminated and system-wide.
    unsafe { RegisterWindowMessageW(name.as_ptr()) }
}

fn run_message_loop() -> io::Result<()> {
    let mut message = MSG::default();
    loop {
        // SAFETY: `message` is writable and this thread owns the queue.
        let result = unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        if result == 0 {
            return Ok(());
        }
        // SAFETY: the message was initialised by GetMessageW.
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        // SAFETY: for WM_NCCREATE the system passes a live CREATESTRUCTW whose
        // `lpCreateParams` is the pointer handed to CreateWindowExW.
        let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
        // SAFETY: the pointer came from this thread's Box<Host>.
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize) };
        return 1;
    }

    // The wallpaper and theme changes this procedure triggers are broadcast to
    // every top-level window, this one included, synchronously and while the
    // caller still holds `&mut Host`. Answering here keeps the host from being
    // aliased, so these messages must never reach the host.
    if matches!(
        message,
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED
    ) {
        // SAFETY: unhandled messages are forwarded with their parameters.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }

    // The context menu and the error boxes run modal loops that dispatch
    // messages while their caller still holds `&mut Host`, so nothing may touch
    // the host while one is running. Dropping a timer tick, a clock change or a
    // resume costs nothing: the timer stays armed, so the next tick reconciles
    // and re-registers the tray icon. The positioning result is the one message
    // that cannot be dropped, so it is parked until the loop is over.
    if tray_icon::modal() {
        if message == LOCATION_READY {
            PARKED_LOCATION.with(|parked| parked.set(Some(lparam)));
        }
        // SAFETY: unhandled messages are forwarded with their parameters.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }

    // SAFETY: the value was stored by WM_NCCREATE above and lives as long as
    // the window.
    let host = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *mut Host;
    let parked = PARKED_LOCATION.with(Cell::take);

    // SAFETY: the pointer was stored by WM_NCCREATE and the window is still
    // alive, so the host allocation is valid.
    let Some(host) = (unsafe { host.as_mut() }) else {
        // SAFETY: messages without a host must still reach the default
        // procedure with their original parameters.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };

    if let Some(parked) = parked {
        // SAFETY: the worker allocated this box and the modal branch above
        // parked the pointer instead of reclaiming it, so this is the one place
        // it is freed.
        let result =
            unsafe { *Box::from_raw(parked as *mut Result<location::Location, LocationError>) };
        finish_location(host, result);
    }

    if message != 0 && message == TASKBAR_CREATED.load(Ordering::Acquire) {
        diagnostics::log("taskbar recreated");
        refresh_tray(host);
        return 0;
    }

    match message {
        tray_icon::CALLBACK_MESSAGE => {
            if tray_icon::callback_event(lparam).is_some_and(tray_icon::wants_context_menu) {
                handle_menu(host);
            }
            0
        }
        WM_TIMER if wparam == TIMER_SCHEDULE => {
            tick(host);
            0
        }
        WM_POWERBROADCAST => {
            if wparam == PBT_APMRESUMEAUTOMATIC as usize || wparam == PBT_APMRESUMESUSPEND as usize
            {
                diagnostics::log("resumed from sleep");
                reconcile(host, false);
                refresh_tray(host);
                reschedule(host);
            }
            1
        }
        WM_TIMECHANGE => {
            diagnostics::log("system time or time zone changed");
            reconcile(host, false);
            refresh_tray(host);
            reschedule(host);
            0
        }
        WM_DISPLAYCHANGE => {
            refresh_tray(host);
            0
        }
        LOCATION_READY => {
            // SAFETY: the worker allocated this box with Box::into_raw and
            // this branch reclaims it exactly once.
            let result =
                unsafe { *Box::from_raw(lparam as *mut Result<location::Location, LocationError>) };
            finish_location(host, result);
            0
        }
        WM_DESTROY => {
            // SAFETY: the timer belongs to this window; removing a missing
            // timer is harmless.
            unsafe { KillTimer(window, TIMER_SCHEDULE) };
            host.tray.remove();
            post_quit_message();
            0
        }
        // SAFETY: unhandled messages are forwarded with their parameters.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

fn post_quit_message() {
    // SAFETY: called on the message-loop thread from WM_DESTROY.
    unsafe { PostQuitMessage(0) };
}

impl Host {
    fn startup(&mut self, generated: bool) {
        if generated {
            // The configuration was written a moment ago, so its coordinates
            // are still the fallback. Windows is asked once for a position and
            // the values are replaced when it answers; a timeout or a refusal
            // simply leaves the fallback in place.
            diagnostics::log("configuration generated, starting detection");
            self.start_location(false);
        }

        // On startup the desired wallpaper is always applied when automatic
        // switching is enabled, so the desktop matches the current phase even
        // after the user changed it by hand while the app was not running.
        reconcile(self, self.app.config.state.auto_switch);

        // Nothing above arms the timer when the coordinates are already known,
        // so a plain start would never wake up again and every transition after
        // it would be missed until a menu click, a clock change or a resume.
        reschedule(self);
        diagnostics::log(&format!(
            "schedule armed, next change at {}",
            self.app
                .next_change
                .map_or_else(|| "--:--".to_owned(), local_label)
        ));
    }

    fn start_location(&mut self, report_error: bool) {
        if self.locating {
            return;
        }
        self.locating = true;
        self.report_location_error = report_error;
        refresh_tray(self);
        let window = self.window as usize;
        let spawned = thread::Builder::new()
            .name("location".to_owned())
            .spawn(move || {
                let result = location::detect();
                let boxed = Box::into_raw(Box::new(result));
                // SAFETY: the pointer travels to the message loop, which
                // reclaims it exactly once on the UI thread.
                unsafe { PostMessageW(window as HWND, LOCATION_READY, 0, boxed as LPARAM) };
            });
        if let Err(error) = spawned {
            self.locating = false;
            self.report_location_error = false;
            diagnostics::log(&format!("cannot start location worker: {error}"));
            if report_error {
                tray_icon::show_error(&format!("无法启动定位线程：{error}"));
            }
        }
    }
}

fn tick(host: &mut Host) {
    reconcile(host, false);
    refresh_tray(host);
    reschedule(host);
}

/// Recomputes the schedule and applies the wallpaper when the phase changed.
fn reconcile(host: &mut Host, force: bool) {
    let location = host.app.config.location();
    let zone = match SystemTimeZone::current() {
        Ok(zone) => zone,
        Err(error) => {
            diagnostics::log(&format!("cannot read the time zone: {error}"));
            return;
        }
    };
    let evaluation = match schedule::evaluate(&zone, location, now_unix_seconds()) {
        Ok(evaluation) => evaluation,
        Err(error) => {
            diagnostics::log(&format!("cannot evaluate the schedule: {error}"));
            return;
        }
    };
    host.app.next_change = evaluation.next.map(|transition| transition.at);

    if !host.app.config.state.auto_switch {
        return;
    }
    let Some(phase) = evaluation.phase else {
        diagnostics::log("no sunrise or sunset for this date, wallpaper left unchanged");
        return;
    };
    if force || host.app.applied != Some(phase) {
        if let Err(message) = apply_phase(host, phase) {
            diagnostics::log(&message);
        }
    }

    // The theme is independent of the wallpaper: a missing image must not
    // block it, and a failed write must not block the wallpaper.
    let theme = Theme::for_phase(phase);
    if force || host.app.theme_applied != Some(theme) {
        apply_theme(host, theme);
    }
}

fn apply_phase(host: &mut Host, phase: Phase) -> Result<(), String> {
    let path = host.app.wallpaper_for(phase);
    if path.as_os_str().is_empty() {
        return Err(format!("no {phase:?} wallpaper configured"));
    }
    if !path.exists() {
        return Err(format!("wallpaper missing: {}", path.display()));
    }
    wallpaper::set(&path).map_err(|error| format!("cannot set {}: {error}", path.display()))?;
    host.app.applied = Some(phase);
    diagnostics::log(&format!("applied {phase:?} wallpaper {}", path.display()));
    Ok(())
}

/// Applies the theme that belongs to a phase, logging any failure.
fn apply_theme(host: &mut Host, theme: Theme) {
    let targets = host.app.config.theme.targets();
    if !targets.any() {
        return;
    }
    match theme::apply(theme, targets, host.app.config.theme.clear_color_prevalence) {
        Ok(()) => host.app.theme_applied = Some(theme),
        Err(error) => diagnostics::log(&format!("cannot apply the {theme:?} theme: {error}")),
    }
}

/// Applies a theme chosen from the menu and stops automatic switching.
fn apply_theme_manually(host: &mut Host, theme: Theme) {
    let targets = host.app.config.theme.targets();
    if !targets.any() {
        diagnostics::log("manual theme apply ignored: no theme target is enabled");
        return;
    }
    match theme::apply(theme, targets, host.app.config.theme.clear_color_prevalence) {
        Ok(()) => {
            host.app.theme_applied = Some(theme);
            if host.app.config.state.auto_switch {
                host.app.config.state.auto_switch = false;
                save_config(host);
                diagnostics::log("automatic switching disabled by a manual choice");
            }
            host.app.next_change = None;
            refresh_tray(host);
        }
        Err(error) => {
            let message = format!("cannot apply the {theme:?} theme: {error}");
            diagnostics::log(&message);
            tray_icon::show_error(&message);
        }
    }
}

/// Turns one theme surface on or off and reconciles the theme without forcing
/// the wallpaper, which the user did not ask to change.
fn toggle_theme_target(host: &mut Host, target: Target) {
    let enabled = match target {
        Target::System => {
            host.app.config.theme.system = !host.app.config.theme.system;
            host.app.config.theme.system
        }
        Target::Apps => {
            host.app.config.theme.apps = !host.app.config.theme.apps;
            host.app.config.theme.apps
        }
    };
    save_config(host);
    diagnostics::log(&format!("{target:?} theme target set to {enabled}"));
    host.app.theme_applied = None;
    reconcile(host, false);
    refresh_tray(host);
    reschedule(host);
}

fn refresh_tray(host: &mut Host) {
    let presentation = host.app.presentation();
    if let Err(error) = host.tray.refresh(&presentation) {
        diagnostics::log(&format!("cannot update the tray icon: {error}"));
    }
}

/// Arms the timer so it fires close to the next transition, clamped so it
/// always fires again within ten minutes.
fn reschedule(host: &mut Host) {
    let interval = interval_for(host.app.next_change, now_unix_seconds());
    // SAFETY: the timer belongs to this window and the callback is delivered
    // to the message loop of this thread.
    let armed = unsafe { SetTimer(host.window, TIMER_SCHEDULE, interval, None) };
    if armed == 0 {
        diagnostics::log(&format!(
            "cannot arm the schedule timer: {}",
            io::Error::last_os_error()
        ));
    }
}

/// Returns the timer interval that wakes the loop for the next transition.
fn interval_for(next_change: Option<i64>, now: i64) -> u32 {
    let Some(at) = next_change else {
        return MAX_INTERVAL_MS;
    };
    // A transition that is already past must wake the loop rather than sleep,
    // and `saturating_sub` would otherwise wrap into a negative interval.
    let seconds = at.saturating_sub(now).max(0);
    let milliseconds = seconds.saturating_mul(1000).min(i64::from(u32::MAX)) as u32;
    milliseconds.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS)
}

fn handle_menu(host: &mut Host) {
    let presentation: Presentation = host.app.presentation();
    let autostart_enabled = autostart::is_enabled().unwrap_or(false);
    let command = host
        .tray
        .context_menu(&presentation, autostart_enabled, host.locating);

    match command {
        Ok(Some(MenuCommand::ToggleAutoSwitch)) => {
            let enabled = !host.app.config.state.auto_switch;
            host.app.config.state.auto_switch = enabled;
            save_config(host);
            diagnostics::log(&format!("automatic switching set to {enabled}"));
            // Switching on immediately checks the current time, exactly like a
            // fresh start does.
            reconcile(host, enabled);
            refresh_tray(host);
            reschedule(host);
        }
        Ok(Some(MenuCommand::ApplyDay)) => apply_manually(host, Phase::Day),
        Ok(Some(MenuCommand::ApplyNight)) => apply_manually(host, Phase::Night),
        Ok(Some(MenuCommand::ToggleThemeSystem)) => toggle_theme_target(host, Target::System),
        Ok(Some(MenuCommand::ToggleThemeApps)) => toggle_theme_target(host, Target::Apps),
        Ok(Some(MenuCommand::ApplyLightTheme)) => apply_theme_manually(host, Theme::Light),
        Ok(Some(MenuCommand::ApplyDarkTheme)) => apply_theme_manually(host, Theme::Dark),
        Ok(Some(MenuCommand::ToggleAutostart)) => {
            if let Err(error) = autostart::set_enabled(!autostart_enabled) {
                tray_icon::show_error(&format!("无法修改开机启动设置：{error}"));
            }
        }
        Ok(Some(MenuCommand::RefreshLocation)) => host.start_location(true),
        Ok(Some(MenuCommand::Exit)) => {
            // Posting instead of destroying keeps `WM_DESTROY` out of this
            // call: `DestroyWindow` would dispatch it synchronously while this
            // function still holds `&mut Host`.
            // SAFETY: the window is owned by this thread and still alive.
            unsafe { PostMessageW(host.window, WM_CLOSE, 0, 0) };
        }
        Ok(None) => {}
        Err(error) => tray_icon::show_error(&format!("无法显示菜单：{error}")),
    }
}

/// Applies a wallpaper chosen from the menu and stops automatic switching.
fn apply_manually(host: &mut Host, phase: Phase) {
    match apply_phase(host, phase) {
        Ok(()) => {
            if host.app.config.state.auto_switch {
                host.app.config.state.auto_switch = false;
                save_config(host);
                diagnostics::log("automatic switching disabled by a manual choice");
            }
            host.app.next_change = None;
            refresh_tray(host);
        }
        Err(message) => {
            diagnostics::log(&message);
            tray_icon::show_error(&message);
        }
    }
}

fn save_config(host: &mut Host) {
    if host.app.changed_on_disk() {
        diagnostics::log("config.toml changed on disk; the in-memory state overwrites it");
    }
    if let Err(error) = host.app.config.save(&host.app.config_path) {
        tray_icon::show_error(&format!("无法写入配置文件：{error}"));
    } else {
        host.app.mark_written();
    }
}

fn finish_location(host: &mut Host, result: Result<location::Location, LocationError>) {
    host.locating = false;
    let report = host.report_location_error;
    host.report_location_error = false;

    match result {
        Ok(position) => {
            host.app.config.location.latitude = position.latitude;
            host.app.config.location.longitude = position.longitude;
            save_config(host);
            diagnostics::log(&format!(
                "location set to {}, {}",
                position.latitude, position.longitude
            ));
            // The new coordinates change the schedule, so the wallpaper is
            // reapplied immediately when automatic switching is enabled.
            reconcile(host, host.app.config.state.auto_switch);
        }
        Err(error) => {
            diagnostics::log(&format!("location detection failed: {error}"));
            if report {
                tray_icon::show_error(error.message());
            }
        }
    }
    refresh_tray(host);
    reschedule(host);
}

/// Formats a local time for a log line.
fn local_label(at: i64) -> String {
    use crate::clock::TimeZoneRules;
    use crate::date::DateTime;
    SystemTimeZone::current()
        .and_then(|zone| zone.utc_to_local(DateTime::from_unix_seconds(at)))
        .map_or_else(|_| "--:--".to_owned(), |local| local.format_hh_mm())
}

#[cfg(test)]
mod tests {
    use super::{MAX_INTERVAL_MS, MIN_INTERVAL_MS, interval_for, local_label};

    #[test]
    fn formats_a_transition_time_in_local_time() {
        let label = local_label(1_797_202_500);
        assert_eq!(label.len(), 5, "{label}");
        assert!(label.contains(':'), "{label}");
    }

    #[test]
    fn wakes_up_at_the_transition_without_oversleeping() {
        assert_eq!(interval_for(Some(1_000), 1_000), MIN_INTERVAL_MS);
        assert_eq!(interval_for(Some(1_060), 1_000), 60_000);
        assert_eq!(interval_for(Some(9_999), 1_000), MAX_INTERVAL_MS);
        // A transition that already passed or a missing one must not spin.
        assert_eq!(interval_for(Some(900), 1_000), MIN_INTERVAL_MS);
        assert_eq!(interval_for(None, 1_000), MAX_INTERVAL_MS);
    }
}
