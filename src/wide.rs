//! Null-terminated UTF-16 helpers for the Win32 API.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

/// Encodes a value as a null-terminated UTF-16 string.
pub fn encode(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

/// Copies a UTF-16 string into a fixed-size Win32 buffer, truncating if needed
/// and always leaving room for the terminating null.
pub fn copy_into(destination: &mut [u16], value: &str) {
    destination.fill(0);
    let capacity = destination.len().saturating_sub(1);
    for (slot, character) in destination
        .iter_mut()
        .take(capacity)
        .zip(value.encode_utf16())
    {
        *slot = character;
    }
}

#[cfg(test)]
mod tests {
    use super::{copy_into, encode};

    #[test]
    fn encodes_with_a_terminating_null() {
        assert_eq!(encode("ab"), vec![97, 98, 0]);
        assert_eq!(encode(""), vec![0]);
    }

    #[test]
    fn encodes_non_ascii_characters_as_utf16() {
        assert_eq!(encode("夜"), vec![0x591c, 0]);
        assert_eq!(encode("🙂"), vec![0xd83d, 0xde42, 0]);
    }

    #[test]
    fn copies_utf16_leaving_room_for_a_terminating_null() {
        let mut destination = [99_u16; 5];
        copy_into(&mut destination, "Bright");
        assert_eq!(destination, [66, 114, 105, 103, 0]);
    }

    #[test]
    fn truncates_instead_of_overflowing() {
        let mut destination = [99_u16; 4];
        copy_into(&mut destination, "夜间壁纸");
        assert_eq!(destination, [0x591c, 0x95f4, 0x58c1, 0]);
    }
}
