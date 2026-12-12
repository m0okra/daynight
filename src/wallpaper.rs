//! Reading and writing the desktop wallpaper through the documented API.

use std::io;
use std::path::Path;

use windows_sys::Win32::Foundation::MAX_PATH;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE,
    SystemParametersInfoW,
};

use crate::wide;

/// Sets the desktop wallpaper for the current user.
///
/// `SPIF_UPDATEINIFILE` lets the shell persist the change itself, so this
/// function never writes to the registry directly.
///
/// # Errors
///
/// Returns an error when the path is longer than `MAX_PATH` or when the shell
/// rejects the request.
pub fn set(path: &Path) -> io::Result<()> {
    let value = wide::encode(path.as_os_str());
    // MAX_PATH counts the terminating null.
    if value.len() > MAX_PATH as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wallpaper path is longer than MAX_PATH",
        ));
    }
    // SAFETY: `value` is a null-terminated wide string that stays alive for
    // the call, and the flags carry no pointer data.
    let applied = unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            value.as_ptr().cast_mut().cast(),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    };
    if applied == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Returns the wallpaper path the shell currently reports.
///
/// # Errors
///
/// Returns an error when the shell refuses to report the value.
pub fn current() -> io::Result<String> {
    let mut buffer = vec![0_u16; MAX_PATH as usize];
    // SAFETY: `buffer` holds `MAX_PATH` wide characters and the length is
    // passed alongside it, as the API requires.
    let applied = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            MAX_PATH,
            buffer.as_mut_ptr().cast(),
            0,
        )
    };
    if applied == 0 {
        return Err(io::Error::last_os_error());
    }
    let length = buffer
        .iter()
        .position(|character| *character == 0)
        .unwrap_or(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..length]))
}

/// Returns the final path component of a wallpaper path for display.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::file_name;
    use std::path::Path;

    #[test]
    fn extracts_the_file_name_of_a_windows_path() {
        assert_eq!(
            file_name(Path::new(r"C:\Users\m0okra\Pictures\桌面\偶玛记忆大厅.png")),
            "偶玛记忆大厅.png"
        );
    }

    #[test]
    fn falls_back_to_the_whole_path_without_a_file_name() {
        assert_eq!(file_name(Path::new(r"C:\")), r"C:\");
        assert_eq!(file_name(Path::new("")), "");
    }
}
