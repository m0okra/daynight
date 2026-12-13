//! First-run provisioning: seed both wallpapers from the current desktop.
//!
//! A fresh installation has no configuration at all, so instead of inventing
//! two paths it copies whatever image the shell is currently showing next to
//! the executable as `day.*` and `night.*`. The user then replaces one of the
//! two with the picture they want for that phase.
//!
//! Files that are already there are reused, so deleting `config.toml` cannot
//! overwrite a pair the user has arranged.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::config::WallpaperConfig;
use crate::diagnostics;
use crate::wallpaper;

/// Wallpaper formats that Windows can render, preferred by their own name.
const KNOWN_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"];

/// Bytes read from the source to identify the format. `RIFF`/`WEBP` needs 12.
const HEADER_BYTES: usize = 12;

/// Returns the two wallpaper entries for a first run using `directory`.
///
/// `directory` is the folder holding the executable, which is also where the
/// configuration and the log live.
pub fn wallpapers(directory: &Path) -> WallpaperConfig {
    match (existing(directory, "day"), existing(directory, "night")) {
        (Some(day), Some(night)) => {
            diagnostics::log(&format!(
                "provision: reusing {} and {}",
                day.display(),
                night.display()
            ));
            WallpaperConfig { day, night }
        }
        (day, night) => {
            // Resolved once: the current wallpaper is the same for both.
            let source = current_wallpaper();
            WallpaperConfig {
                day: seed(directory, day, "day", source.as_deref()),
                night: seed(directory, night, "night", source.as_deref()),
            }
        }
    }
}

/// Returns the wallpaper path of one phase: the file already next to the
/// executable, or a copy of `source`, or the source itself when copying fails.
fn seed(directory: &Path, existing: Option<PathBuf>, stem: &str, source: Option<&Path>) -> PathBuf {
    if let Some(path) = existing {
        diagnostics::log(&format!("provision: reusing {}", path.display()));
        return path;
    }
    let Some(source) = source else {
        return PathBuf::new();
    };
    match copy(directory, stem, source) {
        Ok(target) => target,
        Err(error) => {
            diagnostics::log(&format!(
                "provision: cannot copy {} to {}: {error}; pointing at the source instead",
                source.display(),
                directory.display()
            ));
            source.to_path_buf()
        }
    }
}

/// Returns the image the shell is currently showing, if it is a real file.
fn current_wallpaper() -> Option<PathBuf> {
    let reported = match wallpaper::current() {
        Ok(reported) => reported,
        Err(error) => {
            diagnostics::log(&format!(
                "provision: cannot read the current wallpaper: {error}"
            ));
            return None;
        }
    };
    if reported.is_empty() {
        diagnostics::log(
            "provision: the desktop has no image wallpaper, leaving both entries empty",
        );
        return None;
    }
    let path = PathBuf::from(&reported);
    if !path.is_file() {
        diagnostics::log(&format!(
            "provision: the current wallpaper is not a file: {reported}"
        ));
        return None;
    }
    Some(path)
}

/// Copies `source` into `directory` as `<stem>.<extension>`.
fn copy(directory: &Path, stem: &str, source: &Path) -> io::Result<PathBuf> {
    let target = directory.join(format!("{stem}.{}", extension(source)?));
    if target == source {
        return Ok(target);
    }
    fs::copy(source, &target)?;
    diagnostics::log(&format!(
        "provision: copied {} to {}",
        source.display(),
        target.display()
    ));
    Ok(target)
}

/// Returns the file next to the executable that already carries `stem`, if any.
fn existing(directory: &Path, stem: &str) -> Option<PathBuf> {
    let mut found: Option<PathBuf> = None;
    for entry in fs::read_dir(directory).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let matches_stem = path
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case(stem));
        let known_extension = path
            .extension()
            .is_some_and(|extension| is_known(extension.to_string_lossy().as_ref()));
        if !matches_stem || !known_extension {
            continue;
        }
        // Two files with the same stem differ only in extension; keep the
        // first in sorted order so repeated runs agree.
        if found.as_ref().is_none_or(|current| path < *current) {
            found = Some(path);
        }
    }
    found
}

fn is_known(extension: &str) -> bool {
    KNOWN_EXTENSIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

/// Returns the extension to use for the copy.
///
/// The source's own extension wins when it is a wallpaper format. The
/// slideshow cache (`TranscodedWallpaper`) has none at all, so the header is
/// sniffed instead; BMP is the last resort, and Windows sniffs the content
/// anyway, so a wrong extension only affects how the file looks in Explorer.
fn extension(source: &Path) -> io::Result<String> {
    if let Some(extension) = source.extension() {
        let text = extension.to_string_lossy().to_ascii_lowercase();
        if is_known(&text) {
            return Ok(text);
        }
    }
    Ok(sniff(source)?.unwrap_or("bmp").to_owned())
}

/// Identifies the image format from the first bytes of `source`.
fn sniff(source: &Path) -> io::Result<Option<&'static str>> {
    let mut header = Vec::with_capacity(HEADER_BYTES);
    let file = fs::File::open(source)?;
    file.take(HEADER_BYTES as u64).read_to_end(&mut header)?;
    Ok(if header.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if header.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if header.starts_with(b"BM") {
        Some("bmp")
    } else if header.starts_with(b"GIF8") {
        Some("gif")
    } else if header.starts_with(&[0x49, 0x49, 0x2A, 0x00])
        || header.starts_with(&[0x4D, 0x4D, 0x00, 0x2A])
    {
        Some("tif")
    } else if header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    })
}

#[cfg(test)]
mod tests {
    use super::{copy, existing, extension, seed, wallpapers};
    use std::fs;
    use std::path::PathBuf;

    fn workspace(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("daynight-provision-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("temp directory");
        directory
    }

    #[test]
    fn keeps_the_extension_of_the_source() {
        let directory = workspace("extension");
        let source = directory.join("壁纸.JPG");
        fs::write(&source, [0xFF, 0xD8, 0xFF, 0xE0]).expect("write");
        assert_eq!(extension(&source).expect("extension"), "jpg");
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn sniffs_the_format_when_there_is_no_extension() {
        let directory = workspace("sniff");
        let cases: [(&str, &[u8]); 6] = [
            ("png", &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            ("jpg", &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]),
            ("bmp", b"BM\x00\x00\x00\x00"),
            ("gif", b"GIF89a"),
            ("tif", &[0x49, 0x49, 0x2A, 0x00, 0x08]),
            ("webp", b"RIFF\x00\x00\x00\x00WEBPVP8 "),
        ];
        for (expected, bytes) in cases {
            // The slideshow cache is the real-world case: no extension at all.
            let source = directory.join("TranscodedWallpaper");
            fs::write(&source, bytes).expect("write");
            assert_eq!(
                extension(&source).expect("extension"),
                expected,
                "{expected}"
            );
            fs::remove_file(&source).ok();
        }
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn falls_back_to_bmp_for_an_unknown_format() {
        let directory = workspace("fallback");
        let source = directory.join("TranscodedWallpaper");
        fs::write(&source, [0x00, 0x01, 0x02, 0x03]).expect("write");
        assert_eq!(extension(&source).expect("extension"), "bmp");
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn copies_under_the_phase_name() {
        let directory = workspace("copy");
        let source = directory.join("wallpaper.png");
        fs::write(&source, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).expect("write");
        let target = copy(&directory, "day", &source).expect("copy");
        assert_eq!(target, directory.join("day.png"));
        assert_eq!(
            fs::read(&target).expect("read"),
            fs::read(&source).expect("read")
        );
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn reuses_the_files_that_are_already_next_to_the_executable() {
        let directory = workspace("reuse");
        let day = directory.join("day.PNG");
        let night = directory.join("night.jpg");
        fs::write(&day, b"old day").expect("write");
        fs::write(&night, b"old night").expect("write");
        let config = wallpapers(&directory);
        assert_eq!(config.day, day);
        assert_eq!(config.night, night);
        // The contents are untouched, so a pair the user arranged survives
        // deleting the configuration.
        assert_eq!(fs::read(&config.day).expect("read"), b"old day");
        assert_eq!(fs::read(&config.night).expect("read"), b"old night");
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn finds_one_phase_of_an_existing_pair() {
        let directory = workspace("partial");
        let day = directory.join("day.png");
        fs::write(&day, b"old day").expect("write");
        assert_eq!(existing(&directory, "day"), Some(day));
        assert_eq!(existing(&directory, "night"), None);
        // Unrelated files must not be mistaken for a provisioned pair.
        fs::write(directory.join("daynight.exe"), b"MZ").expect("write");
        fs::write(directory.join("day.txt"), b"notes").expect("write");
        assert_eq!(existing(&directory, "day"), Some(directory.join("day.png")));
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn points_at_the_source_when_the_copy_fails() {
        let directory = workspace("failure");
        let source = directory.join("wallpaper.png");
        fs::write(&source, [0x89, b'P', b'N', b'G']).expect("write");
        let missing = directory.join("no-such-folder");
        assert_eq!(seed(&missing, None, "day", Some(&source)), source);
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn leaves_the_entry_empty_without_a_source() {
        let directory = workspace("empty");
        assert_eq!(seed(&directory, None, "day", None), PathBuf::new());
        fs::remove_dir_all(&directory).ok();
    }
}
