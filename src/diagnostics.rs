//! A size-bounded diagnostic log written next to the executable.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Rotate once the active log passes this size, keeping one previous file.
const MAX_LOG_BYTES: u64 = 256 * 1024;
const LOG_FILE: &str = "runtime.log";
const PREVIOUS_FILE: &str = "runtime.previous.log";

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Points the log at `directory`, creating it if needed.
///
/// Initialisation is process-wide and happens once; logging failures never
/// interrupt the application.
pub fn initialise(directory: &Path) {
    let _ = fs::create_dir_all(directory);
    let _ = LOG_PATH.set(directory.join(LOG_FILE));
}

/// Appends one timestamped line to the log.
pub fn log(message: &str) {
    if let Some(path) = LOG_PATH.get() {
        let _ = append(path, message);
    }
}

fn append(path: &Path, message: &str) -> std::io::Result<()> {
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() >= MAX_LOG_BYTES) {
        let previous = path.with_file_name(PREVIOUS_FILE);
        let _ = fs::remove_file(&previous);
        let _ = fs::rename(path, previous);
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{timestamp} pid={} {message}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::{LOG_PATH, MAX_LOG_BYTES, PREVIOUS_FILE, append};

    /// The path is process-wide, so both checks live in one test to avoid
    /// racing other tests for the single initialisation slot.
    #[test]
    fn writes_timestamped_lines_and_rotates_past_the_limit() {
        let directory = std::env::temp_dir().join(format!("daynight-log-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp directory");
        let active = directory.join("runtime.log");
        let _ = LOG_PATH.set(active.clone());

        append(&active, "first line").expect("the log must be writable");
        let contents = std::fs::read_to_string(&active).expect("the log must exist");
        assert!(contents.contains("first line"), "{contents}");
        assert!(contents.contains("pid="), "{contents}");

        std::fs::write(&active, vec![b'x'; MAX_LOG_BYTES as usize + 1]).expect("seed");
        append(&active, "after rotation").expect("the log must be writable");

        let previous = active.with_file_name(PREVIOUS_FILE);
        assert!(previous.exists(), "the previous log must be kept");
        let contents = std::fs::read_to_string(&active).expect("the log must exist");
        assert!(contents.contains("after rotation"));
        assert!(contents.len() < MAX_LOG_BYTES as usize);

        std::fs::remove_dir_all(&directory).ok();
    }
}
