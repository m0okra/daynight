//! The notification-area icon, its tooltip and its context menu.

use std::cell::Cell;
use std::io;
use std::mem;
use std::ptr;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HICON, HMENU, IDI_APPLICATION,
    LoadIconW, MB_ICONERROR, MB_OK, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    MessageBoxW, PostMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WM_APP, WM_CONTEXTMENU, WM_NULL, WM_RBUTTONUP,
};

use crate::phase_icon::PhaseIcon;
use crate::state::Presentation;
use crate::wide;

/// The private message the shell sends for clicks on the icon.
pub const CALLBACK_MESSAGE: u32 = WM_APP + 1;

const ICON_ID: u32 = 1;
const APPLICATION_ICON_RESOURCE_ID: usize = 1;

const MENU_TOGGLE_AUTO: usize = 1001;
const MENU_APPLY_DAY: usize = 1002;
const MENU_APPLY_NIGHT: usize = 1003;
const MENU_AUTOSTART: usize = 1004;
const MENU_REFRESH_LOCATION: usize = 1005;
const MENU_EXIT: usize = 1006;
const MENU_TOGGLE_THEME_SYSTEM: usize = 1007;
const MENU_TOGGLE_THEME_APPS: usize = 1008;
const MENU_APPLY_LIGHT: usize = 1009;
const MENU_APPLY_DARK: usize = 1010;

/// A command chosen from the tray menu.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuCommand {
    /// Turn automatic switching on or off.
    ToggleAutoSwitch,
    /// Apply the daytime wallpaper and stop switching automatically.
    ApplyDay,
    /// Apply the night-time wallpaper and stop switching automatically.
    ApplyNight,
    /// Let the system theme follow the phase, or stop following it.
    ToggleThemeSystem,
    /// Let the application theme follow the phase, or stop following it.
    ToggleThemeApps,
    /// Apply the light theme now and stop switching automatically.
    ApplyLightTheme,
    /// Apply the dark theme now and stop switching automatically.
    ApplyDarkTheme,
    /// Register or unregister the executable for autostart.
    ToggleAutostart,
    /// Ask Windows for the current position.
    RefreshLocation,
    /// Quit the application.
    Exit,
}

thread_local! {
    /// How many modal loops owned by this module are running on this thread.
    static MODAL_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Returns whether a modal loop is running on this thread.
///
/// The context menu and the error boxes dispatch messages while their caller
/// still holds the host, so the window procedure must leave it alone.
pub fn modal() -> bool {
    MODAL_DEPTH.with(|depth| depth.get() > 0)
}

/// Marks the thread as running a modal loop for as long as the guard lives.
struct Modal;

impl Modal {
    fn enter() -> Self {
        MODAL_DEPTH.with(|depth| depth.set(depth.get() + 1));
        Self
    }
}

impl Drop for Modal {
    fn drop(&mut self) {
        MODAL_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// The icon registered with the shell.
pub struct TrayIcon {
    window: HWND,
    icon: Option<PhaseIcon>,
    registered: bool,
}

impl TrayIcon {
    /// Creates a tray icon bound to `window` without registering it yet.
    pub fn new(window: HWND) -> Self {
        Self {
            window,
            icon: None,
            registered: false,
        }
    }

    /// Registers the icon or refreshes its glyph and tooltip.
    ///
    /// # Errors
    ///
    /// Returns an error when the shell refuses both the update and the
    /// registration.
    pub fn refresh(&mut self, presentation: &Presentation) -> io::Result<()> {
        let icon = presentation
            .applied
            .and_then(|phase| PhaseIcon::create(phase).ok());
        let handle = icon
            .as_ref()
            .map_or_else(application_icon, PhaseIcon::handle);
        if handle.is_null() {
            return Err(io::Error::other("no icon handle available"));
        }

        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = CALLBACK_MESSAGE;
        data.hIcon = handle;
        wide::copy_into(&mut data.szTip, &presentation.tooltip());

        // SAFETY: `data` is fully initialised with its exact ABI size and live
        // handles. Repeating the update is idempotent, and a missing icon is
        // reported so it can be added instead.
        let updated = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0;
        if !updated {
            // SAFETY: the same complete record can register a missing icon.
            if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }

        // An icon left behind by a copy that did not shut down cleanly can be
        // updated without being re-added, and would then keep the default
        // version 3, whose callbacks `callback_event` cannot decode. So the
        // version is set on the first refresh of this process too, not only
        // after an add.
        if !updated || !self.registered {
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            // SAFETY: `data` identifies the icon registered by this process.
            if unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) } == 0 {
                if !updated {
                    // SAFETY: best-effort cleanup of the icon this call added.
                    unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
                }
                return Err(io::Error::last_os_error());
            }
        }

        self.registered = true;
        // The shell copies the image, so the previous glyph can be released
        // now that the new one is in place.
        self.icon = icon;
        Ok(())
    }

    /// Removes the icon from the notification area.
    pub fn remove(&mut self) {
        if !self.registered {
            return;
        }
        let data = self.data();
        // SAFETY: `data` identifies the icon registered by this process.
        unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
        self.registered = false;
    }

    /// Shows the context menu and returns the chosen command.
    ///
    /// # Errors
    ///
    /// Returns an error when the menu cannot be created or the cursor position
    /// cannot be read.
    pub fn context_menu(
        &self,
        presentation: &Presentation,
        autostart: bool,
        locating: bool,
    ) -> io::Result<Option<MenuCommand>> {
        let menu = Menu::create()?;
        let auto_label = if presentation.auto_switch {
            "关闭自动切换"
        } else {
            "开启自动切换"
        };
        menu.append(MF_STRING, MENU_TOGGLE_AUTO, auto_label)?;
        menu.append(MF_STRING, MENU_APPLY_DAY, "设为日间壁纸")?;
        menu.append(MF_STRING, MENU_APPLY_NIGHT, "设为夜间壁纸")?;
        menu.separator()?;
        menu.append(
            MF_STRING
                | if presentation.theme_system {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
            MENU_TOGGLE_THEME_SYSTEM,
            "切换系统主题",
        )?;
        menu.append(
            MF_STRING
                | if presentation.theme_apps {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
            MENU_TOGGLE_THEME_APPS,
            "切换应用主题",
        )?;
        // Applying a theme needs at least one surface to write to.
        let theme_flags = if presentation.theme_system || presentation.theme_apps {
            MF_STRING
        } else {
            MF_GRAYED
        };
        menu.append(theme_flags, MENU_APPLY_LIGHT, "立即应用浅色主题")?;
        menu.append(theme_flags, MENU_APPLY_DARK, "立即应用深色主题")?;
        menu.separator()?;
        menu.append(
            MF_STRING | if autostart { MF_CHECKED } else { MF_UNCHECKED },
            MENU_AUTOSTART,
            "随 Windows 启动",
        )?;
        menu.append(
            if locating { MF_GRAYED } else { MF_STRING },
            MENU_REFRESH_LOCATION,
            "刷新经纬度配置",
        )?;
        menu.separator()?;
        menu.append(MF_STRING, MENU_EXIT, "退出")?;

        // SAFETY: `self.window` is the live message window that owns the menu.
        unsafe { SetForegroundWindow(self.window) };
        let mut point = POINT::default();
        // SAFETY: `point` is a writable output structure.
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // The guard tells the window procedure that this modal loop dispatches
        // messages while the caller still holds the host.
        let chosen = {
            let _modal = Modal::enter();
            // SAFETY: the menu and the owner window stay valid for this
            // synchronous call, which returns the identifier because of
            // `TPM_RETURNCMD`.
            (unsafe {
                TrackPopupMenu(
                    menu.handle,
                    TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                    point.x,
                    point.y,
                    0,
                    self.window,
                    ptr::null(),
                )
            }) as usize
        };
        drop(menu);
        // SAFETY: posting WM_NULL finishes the menu dismissal that
        // `SetForegroundWindow` relies on.
        unsafe { PostMessageW(self.window, WM_NULL, 0, 0) };

        Ok(match chosen {
            MENU_TOGGLE_AUTO => Some(MenuCommand::ToggleAutoSwitch),
            MENU_APPLY_DAY => Some(MenuCommand::ApplyDay),
            MENU_APPLY_NIGHT => Some(MenuCommand::ApplyNight),
            MENU_TOGGLE_THEME_SYSTEM => Some(MenuCommand::ToggleThemeSystem),
            MENU_TOGGLE_THEME_APPS => Some(MenuCommand::ToggleThemeApps),
            MENU_APPLY_LIGHT => Some(MenuCommand::ApplyLightTheme),
            MENU_APPLY_DARK => Some(MenuCommand::ApplyDarkTheme),
            MENU_AUTOSTART => Some(MenuCommand::ToggleAutostart),
            MENU_REFRESH_LOCATION => Some(MenuCommand::RefreshLocation),
            MENU_EXIT => Some(MenuCommand::Exit),
            _ => None,
        })
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: ICON_ID,
            ..NOTIFYICONDATAW::default()
        }
    }
}

/// Returns the conversation of a version-4 tray callback for this icon.
///
/// The shell packs the event in the low word and the icon identifier in the
/// high word.
pub fn callback_event(lparam: LPARAM) -> Option<u32> {
    let packed = lparam as u32;
    (packed >> 16 == ICON_ID).then_some(packed & 0xffff)
}

/// Returns whether a version-4 callback asks for the context menu.
pub fn wants_context_menu(event: u32) -> bool {
    event == WM_CONTEXTMENU || event == WM_RBUTTONUP
}

/// Loads the icon embedded in the executable, falling back to the stock one.
pub fn application_icon() -> HICON {
    // SAFETY: a null module name selects this executable and the resource
    // identifiers below are compile-time constants.
    unsafe {
        let module = GetModuleHandleW(ptr::null());
        let icon = LoadIconW(module, APPLICATION_ICON_RESOURCE_ID as *const u16);
        if icon.is_null() {
            LoadIconW(ptr::null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    }
}

/// Shows a modal error message.
pub fn show_error(message: &str) {
    let message = wide::encode(message);
    let title = wide::encode("Day Night Wallpaper");
    let _modal = Modal::enter();
    // SAFETY: both strings are null-terminated and no owner window is needed.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

struct Menu {
    handle: HMENU,
}

impl Menu {
    fn create() -> io::Result<Self> {
        // SAFETY: CreatePopupMenu takes no pointer arguments.
        let handle = unsafe { CreatePopupMenu() };
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self { handle })
        }
    }

    fn append(&self, flags: u32, id: usize, label: &str) -> io::Result<()> {
        let label = wide::encode(label);
        // SAFETY: the menu is owned by this wrapper and `label` is
        // null-terminated for the duration of the call.
        if unsafe { AppendMenuW(self.handle, flags, id, label.as_ptr()) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn separator(&self) -> io::Result<()> {
        // SAFETY: a separator ignores the identifier and label pointer.
        if unsafe { AppendMenuW(self.handle, MF_SEPARATOR, 0, ptr::null()) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: this wrapper exclusively owns the menu handle.
        unsafe { DestroyMenu(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::{callback_event, wants_context_menu};
    use crate::schedule::Phase;
    use crate::state::Presentation;
    use std::path::PathBuf;

    #[test]
    fn decodes_version_four_callbacks_for_only_our_icon() {
        assert_eq!(callback_event(0x0001_0405), Some(0x0405));
        assert_eq!(callback_event(0x0001_007b), Some(0x007b));
        assert_eq!(callback_event(0x0002_0405), None);
        assert_eq!(callback_event(0x0405), None);
    }

    #[test]
    fn only_right_click_events_open_the_menu() {
        assert!(wants_context_menu(0x007b));
        assert!(wants_context_menu(0x0205));
        assert!(!wants_context_menu(0x0202));
    }

    #[test]
    fn the_presentation_used_for_the_menu_is_the_state_tooltip() {
        let presentation = Presentation {
            applied: Some(Phase::Night),
            applied_path: Some(PathBuf::from(r"C:\a\偶玛记忆大厅.png")),
            next_change: Some("06:55".to_owned()),
            auto_switch: true,
            theme_system: false,
            theme_apps: false,
        };
        assert_eq!(
            presentation.tooltip(),
            "夜间 · 偶玛记忆大厅.png\n下次切换 06:55"
        );
    }
}
