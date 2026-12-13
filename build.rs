//! Generates the application icon and compiles it into the executable.
//!
//! The icon is drawn here rather than stored as a binary asset so the whole
//! repository stays text. The Windows resource compiler from the installed
//! SDK turns the generated `.ico` and a version block into a `.res` that the
//! linker embeds.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Icon sizes embedded in the executable, in pixels.
const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 128];

const SUN: (u8, u8, u8) = (255, 196, 61);
const MOON: (u8, u8, u8) = (198, 211, 240);

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let icon = output.join("daynight.ico");
    let header = output.join("daynight-version.h");
    let script = output.join("daynight.rc");
    let resource = output.join("daynight.res");

    fs::write(&icon, build_icon()).expect("the icon is generated in memory");
    fs::write(&header, version_header()).expect("the version header is generated");
    fs::write(&script, resource_script(&header, &icon)).expect("the resource script is generated");

    let compiler = find_resource_compiler().expect(
        "the Windows SDK resource compiler rc.exe was not found; \
         install the Windows SDK or set WindowsSdkVerBinPath",
    );
    let status = Command::new(&compiler)
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg(&script)
        .status()
        .unwrap_or_else(|error| panic!("failed to run {}: {error}", compiler.display()));
    assert!(status.success(), "rc.exe failed with status {status}");

    println!("cargo:rustc-link-arg-bin=daynight={}", resource.display());
}

fn version_header() -> String {
    let version = env::var("CARGO_PKG_VERSION").expect("cargo sets the package version");
    let mut parts = version.split('.');
    let mut component = || {
        parts
            .next()
            .and_then(|part| part.parse::<u16>().ok())
            .expect("Windows version components must be numbers that fit in 16 bits")
    };
    let major = component();
    let minor = component();
    let patch = component();
    // Both the numeric block and the strings use the four-part form, so what
    // Explorer and PowerShell report cannot drift apart.
    format!(
        "#define DAYNIGHT_VERSION_NUMERIC {major},{minor},{patch},0\n\
         #define DAYNIGHT_VERSION_STRING \"{major}.{minor}.{patch}.0\\0\"\n"
    )
}

fn resource_script(header: &Path, icon: &Path) -> String {
    let header = header.display().to_string().replace('\\', "/");
    let icon = icon.display().to_string().replace('\\', "/");
    format!(
        "#include \"{header}\"\n\
         \n\
         1 ICON \"{icon}\"\n\
         \n\
         1 VERSIONINFO\n\
         FILEVERSION DAYNIGHT_VERSION_NUMERIC\n\
         PRODUCTVERSION DAYNIGHT_VERSION_NUMERIC\n\
         FILEFLAGSMASK 0x3fL\n\
         FILEFLAGS 0x0L\n\
         FILEOS 0x40004L\n\
         FILETYPE 0x1L\n\
         FILESUBTYPE 0x0L\n\
         BEGIN\n\
         \x20   BLOCK \"StringFileInfo\"\n\
         \x20   BEGIN\n\
         \x20       BLOCK \"040904b0\"\n\
         \x20       BEGIN\n\
         \x20           VALUE \"FileDescription\", \"Day Night Wallpaper\\0\"\n\
         \x20           VALUE \"FileVersion\", DAYNIGHT_VERSION_STRING\n\
         \x20           VALUE \"InternalName\", \"daynight\\0\"\n\
         \x20           VALUE \"OriginalFilename\", \"daynight.exe\\0\"\n\
         \x20           VALUE \"ProductName\", \"Day Night Wallpaper\\0\"\n\
         \x20           VALUE \"ProductVersion\", DAYNIGHT_VERSION_STRING\n\
         \x20       END\n\
         \x20   END\n\
         \x20   BLOCK \"VarFileInfo\"\n\
         \x20   BEGIN\n\
         \x20       VALUE \"Translation\", 0x0409, 1200\n\
         \x20   END\n\
         END\n"
    )
}

fn find_resource_compiler() -> Option<PathBuf> {
    if let Some(directory) = env::var_os("WindowsSdkVerBinPath") {
        let candidate = PathBuf::from(directory).join(host_arch()).join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let root = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join(r"Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(&root)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    // Newest SDK first so a partially installed older one cannot win.
    versions.sort_unstable_by(|left, right| right.file_name().cmp(&left.file_name()));
    versions
        .into_iter()
        .map(|version| version.join(host_arch()).join("rc.exe"))
        .find(|candidate| candidate.is_file())
}

fn host_arch() -> &'static str {
    match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    }
}

/// Builds a complete ICO container with one 32-bit BMP image per size.
fn build_icon() -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = SIZES.iter().map(|size| (*size, bmp_image(*size))).collect();

    let mut icon = Vec::new();
    icon.extend_from_slice(&0u16.to_le_bytes()); // reserved
    icon.extend_from_slice(&1u16.to_le_bytes()); // resource type: icon
    icon.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = 6 + 16 * images.len();
    for (size, data) in &images {
        // 256 and larger are written as 0 in this byte.
        let dimension = u8::try_from(*size).unwrap_or(0);
        icon.push(dimension);
        icon.push(dimension);
        icon.push(0); // colour count
        icon.push(0); // reserved
        icon.extend_from_slice(&1u16.to_le_bytes()); // planes
        icon.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        icon.extend_from_slice(&(data.len() as u32).to_le_bytes());
        icon.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, data) in images {
        icon.extend_from_slice(&data);
    }
    icon
}

/// Returns one icon image: a `BITMAPINFOHEADER`, the BGRA pixels bottom-up,
/// and the one-bit AND mask.
fn bmp_image(size: u32) -> Vec<u8> {
    let pixels = render(size);
    let xor_size = size * size * 4;
    // One bit per pixel, each row padded to a multiple of four bytes.
    let mask_stride = size.div_ceil(32) * 4;
    let mask_size = mask_stride * size;

    let mut image = Vec::with_capacity((40 + xor_size + mask_size) as usize);
    image.extend_from_slice(&40u32.to_le_bytes()); // biSize
    image.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    image.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight
    image.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    image.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    image.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    image.extend_from_slice(&xor_size.to_le_bytes()); // biSizeImage
    image.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    image.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    image.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    image.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // The colour data is stored bottom-up.
    for row in (0..size).rev() {
        for column in 0..size {
            image.extend_from_slice(&pixels[(row * size + column) as usize].to_le_bytes());
        }
    }
    // A clear mask keeps every pixel; the alpha channel does the real work.
    image.resize(image.len() + mask_size as usize, 0);
    image
}

/// Draws the icon: a two-tone disc whose left half carries sun rays.
fn render(size: u32) -> Vec<u32> {
    let edge = size as f32;
    let centre = edge / 2.0 - 0.5;
    let disc = edge * 0.30;
    let inner = edge * 0.24;
    let ray_reach = edge * 0.46;
    let mut pixels = vec![0_u32; (size * size) as usize];
    for row in 0..size {
        for column in 0..size {
            let dx = column as f32 - centre;
            let dy = row as f32 - centre;
            let distance = (dx * dx + dy * dy).sqrt();
            let mut coverage = 1.0 - smooth(disc - 1.0, disc + 0.5, distance);
            if dx <= 0.0 {
                // Rays only on the day half, which keeps the silhouette from
                // looking like a plain circle.
                let angle = dy.atan2(dx);
                let ray = (angle * 8.0).cos().abs();
                let reach = inner + (ray_reach - inner) * ray.powi(6);
                let rays = (1.0 - smooth(reach - 1.0, reach, distance))
                    * smooth(inner, inner + 1.0, distance);
                coverage = coverage.max(rays);
            }
            if coverage <= 0.0 {
                continue;
            }
            let colour = if dx <= 0.0 { SUN } else { MOON };
            pixels[(row * size + column) as usize] =
                premultiplied(colour.0, colour.1, colour.2, coverage);
        }
    }
    pixels
}

fn smooth(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn premultiplied(red: u8, green: u8, blue: u8, alpha: f32) -> u32 {
    let alpha = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    let scale = |component: u8| u32::from(component) * alpha / 255;
    scale(blue) | (scale(green) << 8) | (scale(red) << 16) | (alpha << 24)
}
