//! Access to the current user's Windows registry configuration.

use std::mem;
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_SZ, RegCloseKey,
    RegCreateKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};

use crate::wide;

/// Reads a value under `HKEY_CURRENT_USER`.
///
/// Returns `Ok(None)` when the key or the value does not exist.
///
/// # Errors
///
/// Returns an error when the key cannot be opened or the value cannot be read.
pub fn read_value(subkey: &str, name: &str) -> std::io::Result<Option<(u32, Vec<u8>)>> {
    let subkey = wide::encode(subkey);
    let name = wide::encode(name);
    let mut key: HKEY = ptr::null_mut();
    // SAFETY: both strings are null-terminated and `key` is a writable output.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(status, "RegOpenKeyExW failed")?;
    let key = Key(key);

    let mut value_type = 0_u32;
    let mut size = 0_u32;
    // SAFETY: the key is open for queries and all output pointers are valid.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut value_type,
            ptr::null_mut(),
            &mut size,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(status, "RegQueryValueExW failed")?;

    let mut bytes = vec![0_u8; size as usize];
    // SAFETY: `bytes` has exactly the size reported by the first query.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut value_type,
            bytes.as_mut_ptr(),
            &mut size,
        )
    };
    check(status, "RegQueryValueExW failed")?;
    bytes.truncate(size as usize);
    Ok(Some((value_type, bytes)))
}

/// Writes a string value under `HKEY_CURRENT_USER`, creating the key if needed.
///
/// # Errors
///
/// Returns an error when the key cannot be created or the value cannot be
/// written.
pub fn write_string(subkey: &str, name: &str, value: &str) -> std::io::Result<()> {
    let words = wide::encode(value);
    let subkey = wide::encode(subkey);
    let name = wide::encode(name);
    let mut key: HKEY = ptr::null_mut();
    // SAFETY: `subkey` is null-terminated and `key` is a writable output.
    let status = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, subkey.as_ptr(), &mut key) };
    check(status, "RegCreateKeyW failed")?;
    let key = Key(key);

    // SAFETY: the key is open for writes, `name` is null-terminated, and
    // `words` is readable for exactly `size` bytes.
    let status = unsafe {
        RegSetValueExW(
            key.0,
            name.as_ptr(),
            0,
            REG_SZ,
            words.as_ptr().cast(),
            (words.len() * mem::size_of::<u16>()) as u32,
        )
    };
    check(status, "RegSetValueExW failed")
}

/// Reads a DWORD value under `HKEY_CURRENT_USER`.
///
/// Returns `Ok(None)` when the key or the value does not exist, and also when
/// the value exists but is not a `REG_DWORD` of exactly four bytes. Callers
/// that treat both as "unknown" do not need to tell them apart.
///
/// # Errors
///
/// Returns an error when the key cannot be opened or the value cannot be read.
pub fn read_dword(subkey: &str, name: &str) -> std::io::Result<Option<u32>> {
    let Some((value_type, bytes)) = read_value(subkey, name)? else {
        return Ok(None);
    };
    Ok(decode_dword(value_type, &bytes))
}

/// Writes a DWORD value under `HKEY_CURRENT_USER`, creating the key if needed.
///
/// # Errors
///
/// Returns an error when the key cannot be opened or created, or when the
/// value cannot be written.
pub fn write_dword(subkey: &str, name: &str, value: u32) -> std::io::Result<()> {
    let subkey = wide::encode(subkey);
    let name = wide::encode(name);
    let mut key: HKEY = ptr::null_mut();
    // SAFETY: both strings are null-terminated and `key` is a writable output.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        // SAFETY: `subkey` is null-terminated and `key` is a writable output.
        let created = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, subkey.as_ptr(), &mut key) };
        check(created, "RegCreateKeyW failed")?;
    } else {
        check(status, "RegOpenKeyExW failed")?;
    }
    let key = Key(key);

    let bytes = value.to_le_bytes();
    // SAFETY: the key is open for writes, `name` is null-terminated, and
    // `bytes` is readable for exactly its length.
    let status = unsafe {
        RegSetValueExW(
            key.0,
            name.as_ptr(),
            0,
            REG_DWORD,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    };
    check(status, "RegSetValueExW failed")
}

fn decode_dword(value_type: u32, bytes: &[u8]) -> Option<u32> {
    if value_type != REG_DWORD {
        return None;
    }
    let bytes: [u8; 4] = bytes.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

/// Deletes a value under `HKEY_CURRENT_USER`, treating a missing value as
/// success.
///
/// # Errors
///
/// Returns an error when the key cannot be opened or the value cannot be
/// deleted.
pub fn delete_value(subkey: &str, name: &str) -> std::io::Result<()> {
    let subkey = wide::encode(subkey);
    let name = wide::encode(name);
    let mut key: HKEY = ptr::null_mut();
    // SAFETY: both strings are null-terminated and `key` is a writable output.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(status, "RegOpenKeyExW failed")?;
    let key = Key(key);

    // SAFETY: the key is open for writes and `name` is null-terminated.
    let status = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(status, "RegDeleteValueW failed")
}

fn check(status: u32, operation: &str) -> std::io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(status as i32).with_context(operation.to_owned()))
    }
}

trait IoContext {
    fn with_context(self, context: String) -> std::io::Error;
}

impl IoContext for std::io::Error {
    fn with_context(self, context: String) -> std::io::Error {
        std::io::Error::new(self.kind(), format!("{context}: {self}"))
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: this wrapper exclusively owns the open registry key.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::decode_dword;
    use windows_sys::Win32::System::Registry::{REG_DWORD, REG_SZ};

    #[test]
    fn decodes_a_little_endian_dword() {
        assert_eq!(decode_dword(REG_DWORD, &[0, 0, 0, 0]), Some(0));
        assert_eq!(decode_dword(REG_DWORD, &[1, 0, 0, 0]), Some(1));
        assert_eq!(decode_dword(REG_DWORD, &[0, 1, 0, 0]), Some(256));
    }

    #[test]
    fn rejects_other_types_and_wrong_lengths() {
        assert_eq!(decode_dword(REG_SZ, &[1, 0, 0, 0]), None);
        assert_eq!(decode_dword(REG_DWORD, &[1, 0]), None);
        assert_eq!(decode_dword(REG_DWORD, &[1, 0, 0, 0, 0]), None);
        assert_eq!(decode_dword(REG_DWORD, &[]), None);
    }
}
