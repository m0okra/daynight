//! Per-user autostart through the `Run` key.

use std::env;
use std::path::Path;

use windows_sys::Win32::System::Registry::REG_SZ;

use crate::registry::{delete_value, read_value, write_string};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "DayNightWallpaper";

/// Returns whether this executable is registered to start with Windows.
///
/// # Errors
///
/// Returns an error when the executable path cannot be resolved or the
/// registry cannot be read.
pub fn is_enabled() -> std::io::Result<bool> {
    let Some((value_type, bytes)) = read_value(RUN_KEY, VALUE_NAME)? else {
        return Ok(false);
    };
    let Some(registered) = decode_string(value_type, &bytes) else {
        return Ok(false);
    };
    Ok(registered.eq_ignore_ascii_case(&current_command()?))
}

/// Registers or unregisters this executable for autostart.
///
/// # Errors
///
/// Returns an error when the executable path cannot be resolved or the
/// registry cannot be written.
pub fn set_enabled(enabled: bool) -> std::io::Result<()> {
    if enabled {
        write_string(RUN_KEY, VALUE_NAME, &current_command()?)
    } else {
        delete_value(RUN_KEY, VALUE_NAME)
    }
}

fn current_command() -> std::io::Result<String> {
    Ok(command_for(&env::current_exe()?))
}

fn command_for(executable: &Path) -> String {
    format!("\"{}\"", executable.display())
}

fn decode_string(value_type: u32, bytes: &[u8]) -> Option<String> {
    if value_type != REG_SZ || bytes.len() % 2 != 0 {
        return None;
    }
    let words = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|character| *character != 0)
        .collect::<Vec<_>>();
    Some(String::from_utf16_lossy(&words))
}

#[cfg(test)]
mod tests {
    use super::{command_for, decode_string};
    use std::path::Path;
    use windows_sys::Win32::System::Registry::{REG_DWORD, REG_SZ};

    #[test]
    fn quotes_the_executable_path() {
        assert_eq!(
            command_for(Path::new(r"C:\Program Files\daynight\daynight.exe")),
            r#""C:\Program Files\daynight\daynight.exe""#
        );
    }

    #[test]
    fn decodes_a_null_terminated_registry_string() {
        let bytes = "DayNightWallpaper\0ignored"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(
            decode_string(REG_SZ, &bytes).as_deref(),
            Some("DayNightWallpaper")
        );
    }

    #[test]
    fn rejects_non_string_and_misaligned_values() {
        assert_eq!(decode_string(REG_DWORD, &[1, 0, 0, 0]), None);
        assert_eq!(decode_string(REG_SZ, &[1]), None);
    }
}
