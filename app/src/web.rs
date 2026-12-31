//! What a browser does differently: no threads, no files. Those chosen are kept in memory under a
//! made-up path, `/web/<number>/<name>`; the page (site/index.html) picks, decodes and saves, and
//! answers later: what is to be done with an answer waits in `Desk` for the next frame.
use crate::app::Studio;
use std::path::{Path, PathBuf};
/// Where the files a browser gave are, and stay in the scenes it saves.
pub const ROOT: &str = "/web";

/// A file dialog, then what to do with the files. In a browser the second comes later.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick(st: &mut Studio, filters: &[(&str, &[&str])], many: bool, then: impl FnOnce(&mut Studio, Vec<PathBuf>) + 'static) {
    let d = filters.iter().fold(FileDialog::new(), |d, (n, e)| d.add_filter(*n, e));
    if let Some(l) = if many { d.pick_files() } else { d.pick_file().map(|f| vec![f]) } { then(st, l) }
}
#[cfg(not(target_arch = "wasm32"))]
pub fn read(p: &Path) -> Result<Vec<u8>, String> { std::fs::read(p).map_err(|e| e.to_string()) }
#[cfg(not(target_arch = "wasm32"))]
pub fn exists(p: &Path) -> bool { p.exists() }

#[cfg(target_arch = "wasm32")]
mod here {
    use super::*;
    use eframe::egui;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use wasm_bindgen::prelude::*;
    type Then = Box<dyn FnOnce(&mut Studio, Vec<PathBuf>)>;
    #[derive(Default)]
    struct Desk { files: HashMap<PathBuf, Vec<u8>>, next: u64, then: Option<Then>, got: Vec<PathBuf>, done: bool, saved: Option<Result<(), String>>, ctx: Option<egui::Context> }
    thread_local! { static DESK: RefCell<Desk> = RefCell::default() }
    fn desk<T>(f: impl FnOnce(&mut Desk) -> T) -> T { DESK.with(|d| f(&mut d.borrow_mut())) }

    /// No threads: the work is done on the spot.
    pub fn spawn<T>(f: impl FnOnce() -> T) { f(); }
    /// The dialogs `pick` does not replace: as if cancelled.
    #[derive(Default)]
    pub struct FileDialog;
    impl FileDialog {
        pub fn new() -> Self { FileDialog }
        pub fn add_filter(self, _: impl Into<String>, _: &[impl ToString]) -> Self { self }
        pub fn set_file_name(self, _: impl Into<String>) -> Self { self }
        pub fn set_directory(self, _: impl AsRef<std::path::Path>) -> Self { self }
        pub fn set_title(self, _: impl Into<String>) -> Self { self }
        pub fn pick_file(self) -> Option<PathBuf> { None }
        pub fn pick_folder(self) -> Option<PathBuf> { None }
        pub fn save_file(self) -> Option<PathBuf> { None }
    }

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = aninim, js_name = pick)]
        fn js_pick(kinds: &str, many: bool);
        #[wasm_bindgen(js_namespace = aninim, js_name = save)]
        fn js_save(name: &str, data: &[u8]);
        #[wasm_bindgen(js_namespace = aninim, js_name = decode)]
        fn js_decode(path: &str, data: &[u8]);
        #[wasm_bindgen(js_namespace = aninim)]
        pub fn recall() -> Option<String>;
        #[wasm_bindgen(js_namespace = aninim)]
        pub fn keep(settings: &str);
        #[wasm_bindgen(js_namespace = aninim)]
        pub fn play(data: &[i16]) -> u32;
        #[wasm_bindgen(js_namespace = aninim)]
        pub fn stop(id: u32);
    }
    pub fn start(ctx: &egui::Context) { desk(|d| (d.ctx, d.next) = (Some(ctx.clone()), web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(1, |t| t.as_millis() as u64))) }
    pub fn pick(_: &mut Studio, filters: &[(&str, &[&str])], many: bool, then: impl FnOnce(&mut Studio, Vec<PathBuf>) + 'static) {
        desk(|d| { d.then = Some(Box::new(then)); d.done = false });
        js_pick(&filters.iter().flat_map(|f| f.1).copied().collect::<Vec<_>>().join(" "), many);
    }
    pub fn read(p: &Path) -> Result<Vec<u8>, String> { desk(|d| d.files.get(p).cloned()).ok_or_else(|| "the browser no longer has this file".into()) }
    pub fn exists(p: &Path) -> bool { desk(|d| d.files.contains_key(p)) }
    /// A sound that came inside a scene.
    pub fn put_sound(p: &Path, data: Vec<u8>) { js_decode(&p.to_string_lossy(), &data); desk(|d| { d.files.insert(p.into(), data); }) }
    pub fn save(name: &str, data: &[u8]) { js_save(name, data) }
    /// Called every frame: what the page has answered since.
    pub fn arrived(st: &mut Studio) {
        if let Some((then, files)) = desk(|d| std::mem::take(&mut d.done).then(|| (d.then.take(), std::mem::take(&mut d.got)))) { if let (Some(then), false) = (then, files.is_empty()) { then(st, files) } }
        if let Some(r) = desk(|d| d.saved.take()) { st.saved_by_browser(r) }
    }
    fn wake() { if let Some(c) = desk(|d| d.ctx.clone()) { c.request_repaint() } }

    // What the page calls.
    /// A chosen file, and the path it is given.
    #[wasm_bindgen]
    pub fn web_file(name: &str, data: Vec<u8>) -> String {
        desk(|d| {
            d.next += 1;
            let p = Path::new(ROOT).join(d.next.to_string()).join(Path::new(name).file_name().unwrap_or("file".as_ref()));
            d.files.insert(p.clone(), data);
            d.got.push(p.clone());
            p.to_string_lossy().into_owned()
        })
    }
    /// All chosen files were given, or there is none.
    #[wasm_bindgen]
    pub fn web_done() { desk(|d| d.done = true); wake() }
    /// A sound decoded: 48000 pairs of samples a second. Empty when it could not be.
    #[wasm_bindgen]
    pub fn web_sound(path: &str, data: Vec<i16>) { crate::media::decoded(Path::new(path), data); wake() }
    /// The scene was handed over, or why not.
    #[wasm_bindgen]
    pub fn web_saved(error: Option<String>) { desk(|d| d.saved = Some(error.map_or(Ok(()), Err))); wake() }
}
#[cfg(not(target_arch = "wasm32"))]
mod here {
    pub use rfd::FileDialog;
    pub use std::thread::spawn;
}
pub use here::*;
