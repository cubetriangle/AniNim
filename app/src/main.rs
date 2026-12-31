#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod fxlog;
mod gpu_fx;
mod gpu_view;
mod addons;
mod app;
mod areas;
mod assoc;
mod autosave;
mod brush_engine;
mod brush_import;
mod brush_library;
mod brush_panel;
mod canvas;
mod color_picker;
mod curve;
mod curve_editor;
mod dialogs;
mod dpi;
mod export_view;
mod groups;
mod icon_data;
mod icons;
mod io;
mod loading;
mod logo;
mod logo_pixels;
mod layer_clip;
mod loop_tool;
mod media;
mod model;
mod modifier_panel;
mod modifiers;
mod node_editor;
mod node_fx;
mod node_layout;
mod node_stack;
mod panels;
mod popup;
mod prefs;
mod raster_tools;
mod reference;
mod render;
mod repeat;
mod rig;
mod pegs;
mod pies;
mod place;
mod script;
mod styles;
mod lua;
mod python;
mod sheet;
mod store;
mod shortcuts;
mod tablet;
mod theme;
mod through;
mod timeline;
mod toonz;
mod tools;
mod text_tool;
mod typed;
mod vector_tools;
mod widgets;
mod web;
mod touch;
mod trackpad;
#[cfg(windows)]
mod win_pad;
#[cfg(target_os = "linux")]
mod linux_pad;
#[cfg(target_os = "linux")]
mod linux_pen;
#[cfg(all(target_os = "linux", test))]
mod linux_desk;
#[cfg(target_os = "macos")]
mod mac_window;
#[cfg(any(target_os = "macos", test))]
mod mac_touch;

use eframe::{egui_wgpu::WgpuConfiguration, wgpu, Renderer};

/// Vulkan only on Windows and Linux. With its default set, wgpu also initialises OpenGL while choosing an adapter,
/// and AMD's OpenGL driver (atio6axx.dll) crashes there on hybrid AMD + NVIDIA laptops.
/// A Mac has Metal instead.
fn backends() -> wgpu::Backends {
    wgpu::util::backend_bits_from_env().unwrap_or(if cfg!(target_os = "macos") { wgpu::Backends::METAL } else { wgpu::Backends::VULKAN })
}

#[cfg(not(target_arch = "wasm32"))]
fn has_adapter() -> bool {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: backends(), ..Default::default() });
    !instance.enumerate_adapters(backends()).is_empty()
}

#[cfg(not(target_arch = "wasm32"))]
/// A panic is written to `crash.log` in the settings folder with its backtrace: started without a
/// console, the app would otherwise close and leave nothing behind.
fn crash_log() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let trace = std::backtrace::Backtrace::force_capture();
        let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        if let Some(dir) = prefs::data_dir() {
            let _ = std::fs::create_dir_all(&dir);
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
                use std::io::Write;
                let _ = writeln!(f, "---- crash at unix time {when}, thread '{thread}', version {}
{info}
{trace}
", env!("CARGO_PKG_VERSION"));
            }
        }
        default(info);
    }));
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    prefs::respell_data_dir();
    crash_log();
    loading::show();
    // Decided up front: winit allows one event loop per process, so a failed run cannot be retried.
    let glow = std::env::args().any(|a| a == "--glow") || !has_adapter();
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_title("AniNim")
        .with_app_id("AniNim")
        .with_icon(logo::window_icon())
        .with_min_inner_size(areas::MIN_SIZE);
    // On Windows, `place` puts the window in its place: maximised from here, it would show empty
    // while the graphics card starts, and at the size given here instead of the whole screen.
    #[cfg(not(windows))]
    let viewport = viewport.with_inner_size(place::RESTORED).with_maximized(true);
    #[cfg(target_os = "macos")]
    let viewport = mac_window::viewport(viewport);
    let options = eframe::NativeOptions {
        renderer: if glow { Renderer::Glow } else { Renderer::Wgpu },
        wgpu_options: WgpuConfiguration {
            supported_backends: backends(),
            power_preference: wgpu::PowerPreference::HighPerformance,
            // One frame in flight, not two: what is drawn under the pointer (the brush outline,
            // a stroke) reaches the screen a frame or two sooner and keeps up with the system
            // cursor. Still in step with the display, so nothing tears.
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: Some(1),
            ..Default::default()
        },
        viewport,
        // The menu winit makes on a Mac quits at once, without asking to save: `App::update` sees
        // to ⌘Q instead.
        #[cfg(target_os = "macos")]
        event_loop_builder: Some(Box::new(|b| { use winit::platform::macos::EventLoopBuilderExtMacOS; b.with_default_menu(false); })),
        // The logo, until the interface is drawn.
        #[cfg(target_os = "macos")]
        window_builder: Some(Box::new(loading::hook)),
        ..Default::default()
    };
    eframe::run_native("AniNim", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;
    std::panic::set_hook(Box::new(|i| web_sys::console::error_1(&i.to_string().into())));
    wasm_bindgen_futures::spawn_local(async {
        let canvas = web_sys::window().unwrap().document().unwrap().get_element_by_id("aninim").unwrap().dyn_into().unwrap();
        let options = eframe::WebOptions {
            wgpu_options: WgpuConfiguration { supported_backends: wgpu::Backends::GL, ..Default::default() },
            ..Default::default()
        };
        if let Err(e) = eframe::WebRunner::new().start(canvas, options, Box::new(|cc| Ok(Box::new(app::App::new(cc))))).await { web_sys::console::error_1(&e) }
    });
}
