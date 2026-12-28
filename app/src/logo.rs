//! The application logo: one embedded SVG, rasterised by resvg at the exact size it is shown at.
use eframe::egui::{self, TextureHandle, TextureOptions};

pub use crate::logo_pixels::render;
/// The window's and the taskbar's icon: the executable's, in colour.
pub fn window_icon() -> egui::IconData {
    let Some(pm) = crate::logo_pixels::app_icon(256) else { return Default::default() };
    let rgba = pm.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    egui::IconData { rgba, width: 256, height: 256 }
}
/// Windows: the window's icons, big (taskbar, Alt Tab) and small (title bar), loaded from the
/// executable's own icon group 1. egui only sets the small one, and the taskbar otherwise reads
/// the executable through the shell's icon cache, which can keep an older picture of the icon.
pub fn set_window_icons(frame: &eframe::Frame) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::{LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, WM_SETICON};
        let Ok(h) = frame.window_handle() else { return };
        let RawWindowHandle::Win32(w) = h.as_raw() else { return };
        let hwnd = w.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        // SAFETY: plain Win32 calls on this process's own module and window.
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let dpi = GetDpiForWindow(hwnd).max(96);
            for (kind, side) in [(ICON_BIG, 32), (ICON_SMALL, 16)] {
                let px = (side * dpi / 96) as i32;
                // Resource id 1, as MAKEINTRESOURCE: the colour app icon.
                let icon = LoadImageW(module, 1 as _, IMAGE_ICON, px, px, LR_DEFAULTCOLOR);
                if !icon.is_null() { SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize); }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = frame;
}
/// Texture of the logo for a size in points, kept until the size or the DPI changes.
pub fn texture(ctx: &egui::Context, points: f32) -> Option<TextureHandle> {
    let px = (points * ctx.pixels_per_point()).round().clamp(16.0, 2048.0) as u32;
    let id = egui::Id::new("app logo");
    if let Some((n, t)) = ctx.data(|d| d.get_temp::<(u32, TextureHandle)>(id)) { if n == px { return Some(t) } }
    let t = ctx.load_texture("logo", crate::render::image(&render(px)?), TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, (px, t.clone())));
    Some(t)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_logo_renders_at_any_size() {
        for px in [16, 48, 256, 700] {
            let p = super::render(px).expect("valid SVG");
            assert_eq!(p.pixel(0, 0).unwrap().alpha(), 0, "rounded corner");
            let c = p.pixel(px / 2, px / 16).unwrap();
            assert!(c.alpha() == 255 && c.blue() > c.red(), "{c:?}");
            let colors: std::collections::HashSet<_> = p.pixels().iter().map(|p| (p.red(), p.green(), p.blue())).collect();
            assert!(colors.len() > 4);
        }
        assert_eq!(super::window_icon().rgba.len(), 256 * 256 * 4);
    }
    #[test]
    fn the_app_and_file_icons_render() {
        use crate::logo_pixels::{app_icon, file_icon};
        for px in [16, 32, 256] {
            let a = app_icon(px).unwrap();
            // The colour icon: a dark teal tile, its corners rounded, with the warm logo on it.
            assert_eq!(a.pixel(0, 0).unwrap().alpha(), 0, "rounded corner");
            let edge = a.pixel(1, px / 2).unwrap();
            assert!(edge.alpha() == 255 && edge.blue() > edge.red(), "{edge:?}");
            assert!(a.pixels().iter().any(|p| p.red() > 200 && p.red() > p.blue() + 40), "orange parts");
            // The file icon: greys only, on a clear background.
            let f = file_icon(px).unwrap();
            assert_eq!(f.pixel(0, 0).unwrap().alpha(), 0);
            assert!(f.pixels().iter().filter(|p| p.alpha() == 255).count() > (px * px / 4) as usize);
            assert!(f.pixels().iter().filter(|p| p.alpha() == 255).all(|c| c.red().abs_diff(c.blue()) < 16 && c.red().abs_diff(c.green()) < 16), "black and white");
        }
    }
}
