//! Tray icons drawn at runtime so the sun and moon glyphs can follow the phase.

use std::io;
use std::mem;
use std::ptr;

use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, HBITMAP, ReleaseDC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON,
};

use crate::schedule::Phase;

/// The largest icon rendered, used when the shell does not report a size.
const MAX_ICON_SIZE: i32 = 32;

const SUN: (u8, u8, u8) = (255, 196, 61);
const SUN_CORE: (u8, u8, u8) = (255, 226, 130);
const MOON: (u8, u8, u8) = (198, 211, 240);
const MOON_SHADE: (u8, u8, u8) = (120, 138, 184);

/// An application-owned icon whose glyph matches the current phase.
pub struct PhaseIcon {
    handle: HICON,
}

impl PhaseIcon {
    /// Renders the icon for `phase` at the shell's small icon size.
    ///
    /// # Errors
    ///
    /// Returns an error when GDI cannot allocate the bitmaps or the icon.
    pub fn create(phase: Phase) -> io::Result<Self> {
        let size = shell_icon_size();
        let pixels = render(phase, size);
        let color = create_color_bitmap(size, &pixels)?;
        let mask = create_mask_bitmap(size);
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        // SAFETY: both bitmaps are live and owned by this function.
        let handle = unsafe { CreateIconIndirect(&info) };
        // SAFETY: CreateIconIndirect copies both bitmaps, so the originals are
        // released here whether or not the icon was created.
        unsafe {
            DeleteObject(color);
            DeleteObject(mask);
        }
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { handle })
    }

    /// Returns the icon handle for `Shell_NotifyIconW`.
    pub fn handle(&self) -> HICON {
        self.handle
    }
}

impl Drop for PhaseIcon {
    fn drop(&mut self) {
        // SAFETY: this wrapper exclusively owns the icon handle.
        unsafe { DestroyIcon(self.handle) };
    }
}

/// Returns the pixel size the shell uses for notification-area icons.
///
/// Rendering at the native size keeps the glyph crisp on every display scale
/// instead of stretching one fixed bitmap.
fn shell_icon_size() -> i32 {
    // SAFETY: GetSystemMetrics takes no pointers.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    if size <= 0 {
        MAX_ICON_SIZE
    } else {
        size.min(MAX_ICON_SIZE)
    }
}

fn create_color_bitmap(size: i32, pixels: &[u32]) -> io::Result<HBITMAP> {
    // SAFETY: a null window requests a screen DC.
    let screen = unsafe { GetDC(ptr::null_mut()) };
    if screen.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut bits: *mut core::ffi::c_void = ptr::null_mut();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            // A negative height selects a top-down DIB, matching the row order
            // of the rendered buffer.
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };
    // SAFETY: `info` describes a 32-bit top-down DIB and `bits` receives the
    // pixel buffer the system allocates for it.
    let bitmap =
        unsafe { CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0) };
    // SAFETY: `screen` came from GetDC for the same null window.
    unsafe { ReleaseDC(ptr::null_mut(), screen) };
    if bitmap.is_null() {
        return Err(io::Error::last_os_error());
    }
    if bits.is_null() {
        // SAFETY: the bitmap is owned here and is not selected into any DC.
        unsafe { DeleteObject(bitmap) };
        return Err(io::Error::other("CreateDIBSection returned no pixels"));
    }
    // SAFETY: the section owns exactly `size * size` 32-bit pixels, which is
    // the length of `pixels`.
    unsafe {
        ptr::copy_nonoverlapping(
            pixels.as_ptr().cast::<u8>(),
            bits.cast::<u8>(),
            mem::size_of_val(pixels),
        );
    }
    Ok(bitmap)
}

fn create_mask_bitmap(size: i32) -> HBITMAP {
    // An all-zero mask keeps every pixel; icons that carry an alpha channel in
    // the colour bitmap must leave the mask clear. Each row is padded to a
    // multiple of four bytes, as a device-independent bitmap requires.
    let edge = size.max(1) as u32;
    let stride = edge.div_ceil(32) * 4;
    let mask = vec![0_u8; (stride * edge) as usize];
    // SAFETY: the buffer matches the requested one-bit dimensions.
    unsafe { CreateBitmap(size, size, 1, 1, mask.as_ptr().cast()) }
}

fn render(phase: Phase, size: i32) -> Vec<u32> {
    let edge = size.max(1) as usize;
    let mut pixels = vec![0_u32; edge * edge];
    let centre = edge as f32 / 2.0 - 0.5;
    let scale = edge as f32 / MAX_ICON_SIZE as f32;
    for y in 0..edge {
        for x in 0..edge {
            let dx = x as f32 - centre;
            let dy = y as f32 - centre;
            let distance = (dx * dx + dy * dy).sqrt();
            let coverage = match phase {
                Phase::Day => sun_coverage(dx, dy, distance, scale),
                Phase::Night => moon_coverage(dx, dy, distance, scale),
            };
            if coverage <= 0.0 {
                continue;
            }
            let colour = match phase {
                Phase::Day => {
                    if distance <= 8.0 * scale {
                        SUN_CORE
                    } else {
                        SUN
                    }
                }
                Phase::Night => {
                    if distance <= 7.0 * scale {
                        MOON
                    } else {
                        MOON_SHADE
                    }
                }
            };
            pixels[y * edge + x] = premultiplied(colour.0, colour.1, colour.2, coverage);
        }
    }
    pixels
}

fn sun_coverage(dx: f32, dy: f32, distance: f32, scale: f32) -> f32 {
    // A disc surrounded by eight rays.
    let disc = 1.0 - smooth(9.0 * scale, 10.5 * scale, distance);
    let angle = dy.atan2(dx);
    // `max(0.0)` leaves eight rays with clear gaps between them; taking the
    // absolute value would double the count and leave no gaps.
    let ray = (angle * 8.0).cos().max(0.0);
    let reach = (11.5 + 4.0 * ray.powi(4)) * scale;
    let rays = (1.0 - smooth(reach - scale, reach, distance))
        * smooth(10.5 * scale, 11.5 * scale, distance);
    disc.max(rays)
}

fn moon_coverage(dx: f32, dy: f32, distance: f32, scale: f32) -> f32 {
    // A disc with a second disc removed, leaving a crescent on the left.
    let outer = 1.0 - smooth(11.0 * scale, 12.5 * scale, distance);
    let cut_dx = dx - 5.5 * scale;
    let cut_dy = dy + 3.0 * scale;
    let cut_distance = (cut_dx * cut_dx + cut_dy * cut_dy).sqrt();
    let cut = 1.0 - smooth(9.0 * scale, 10.0 * scale, cut_distance);
    outer * (1.0 - cut)
}

fn smooth(edge0: f32, edge1: f32, value: f32) -> f32 {
    let span = (edge1 - edge0).max(f32::EPSILON);
    let t = ((value - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn premultiplied(red: u8, green: u8, blue: u8, alpha: f32) -> u32 {
    let alpha = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    let scale = |component: u8| u32::from(component) * alpha / 255;
    scale(blue) | (scale(green) << 8) | (scale(red) << 16) | (alpha << 24)
}

#[cfg(test)]
mod tests {
    use super::{MAX_ICON_SIZE, Phase, moon_coverage, premultiplied, render, smooth, sun_coverage};

    const SCALE: f32 = 1.0;

    #[test]
    fn smoothstep_is_clamped_to_the_unit_range() {
        assert_eq!(smooth(0.0, 1.0, -1.0), 0.0);
        assert_eq!(smooth(0.0, 1.0, 2.0), 1.0);
        assert_eq!(smooth(0.0, 1.0, 0.5), 0.5);
    }

    #[test]
    fn premultiplied_pixels_keep_the_alpha_in_the_top_byte() {
        let opaque = premultiplied(255, 128, 0, 1.0);
        assert_eq!(opaque >> 24, 255);
        assert_eq!(opaque & 0xff, 0);
        assert_eq!((opaque >> 16) & 0xff, 255);
        assert_eq!((opaque >> 8) & 0xff, 128);
        assert_eq!(premultiplied(255, 255, 255, 0.0), 0);
    }

    #[test]
    fn the_glyphs_leave_the_corners_clear() {
        let edge = MAX_ICON_SIZE as usize;
        for phase in [Phase::Day, Phase::Night] {
            let pixels = render(phase, MAX_ICON_SIZE);
            assert_eq!(pixels.len(), edge * edge);
            assert_eq!(pixels[0], 0, "{phase:?} top-left corner");
            assert_eq!(pixels[edge - 1], 0, "{phase:?} top-right corner");
            assert_eq!(pixels[edge * edge - 1], 0, "{phase:?} bottom corner");
        }
    }

    #[test]
    fn the_sun_fills_its_centre_and_the_moon_is_carved() {
        let edge = MAX_ICON_SIZE as usize;
        let centre = (edge / 2) * edge + edge / 2;
        assert_ne!(render(Phase::Day, MAX_ICON_SIZE)[centre], 0, "sun centre");
        // A crescent is a lune, so the geometric centre falls inside the cut.
        assert_eq!(
            render(Phase::Night, MAX_ICON_SIZE)[centre],
            0,
            "moon centre"
        );
        // The body of the crescent sits on the opposite side of the cut.
        let body = (edge / 2) * edge + edge / 2 - 6;
        assert_ne!(render(Phase::Night, MAX_ICON_SIZE)[body], 0, "moon body");
    }

    #[test]
    fn every_supported_size_renders() {
        for size in 16..=MAX_ICON_SIZE {
            for phase in [Phase::Day, Phase::Night] {
                let pixels = render(phase, size);
                assert_eq!(pixels.len(), (size * size) as usize);
                assert!(
                    pixels.iter().any(|pixel| *pixel != 0),
                    "{size}px {phase:?} is empty"
                );
            }
        }
    }

    #[test]
    fn the_moon_is_carved_by_the_second_disc() {
        // The cut disc sits up and to the right of the centre.
        assert!(moon_coverage(5.5, -3.0, 6.3, SCALE) < 0.05);
        assert!(moon_coverage(-8.0, 4.0, 9.0, SCALE) > 0.5);
    }

    #[test]
    fn the_sun_has_rays_beyond_the_disc() {
        // Straight down is the middle of a ray; one sixteenth of a turn away
        // is the gap between two rays.
        assert!(sun_coverage(0.0, 13.0, 13.0, SCALE) > 0.5, "ray");
        let gap = std::f32::consts::FRAC_PI_8;
        let x = 13.0 * gap.cos();
        let y = 13.0 * gap.sin();
        assert!(sun_coverage(x, y, 13.0, SCALE) < 0.5, "gap");
    }
}
