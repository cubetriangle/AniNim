//! Images, video and sound from other programs. Decoding is done by ffmpeg, like MP4 export.
use crate::model::{Project, Raster};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use tiny_skia::Pixmap;

type Res<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String { e.to_string() }
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// A video placed on a layer: one locked unit until Apply Video turns it into drawings.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Clip { pub path: PathBuf, pub start: usize, pub seconds: f64, pub w: u32, pub h: u32 }
/// A sound on a track of its own.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Sound { pub id: u32, pub name: String, pub path: PathBuf, pub start: usize, pub seconds: f64, pub volume: f32, pub muted: bool }

fn frames(seconds: f64, fps: f32) -> usize { ((seconds * fps as f64).round() as usize).max(1) }
impl Sound { pub fn len(&self, fps: f32) -> usize { frames(self.seconds, fps) } }
impl Clip {
    pub fn len(&self, fps: f32) -> usize { frames(self.seconds, fps) }
    pub fn holds(&self, frame: usize, fps: f32) -> bool { (self.start..self.start + self.len(fps)).contains(&frame) }
    /// Size on stage: the whole picture, as large as the document allows.
    pub fn fit(&self, w: u32, h: u32) -> (f32, f32) {
        let k = (w as f32 / self.w.max(1) as f32).min(h as f32 / self.h.max(1) as f32);
        (self.w as f32 * k, self.h as f32 * k)
    }
    fn key(&self, p: &Project) -> VideoKey {
        let (fw, fh) = self.fit(p.width, p.height);
        let k = (self.w as f32 / fw.max(1.0)).min(1.0);
        VideoKey { path: self.path.clone(), fps: (p.fps * 1000.0) as u32, w: ((fw * k).round() as u32).max(2), h: ((fh * k).round() as u32).max(2) }
    }
    /// The picture at a frame, waiting for it: rendering and Apply Video.
    pub fn frame(&self, p: &Project, frame: usize) -> Option<Arc<Raster>> {
        if !self.holds(frame, p.fps) { return None }
        decode(&self.key(p), frame - self.start)
    }
    /// The picture at a frame without ever waiting: the viewer shows the last one meanwhile.
    pub fn peek(&self, ctx: &egui::Context, p: &Project, frame: usize) -> Option<Arc<Raster>> {
        if !self.holds(frame, p.fps) { return None }
        let (key, k) = (self.key(p), frame - self.start);
        ask(ctx, &key, k);
        let mut c = lock(cache());
        let hit = c.get(&key, k);
        if let Some(r) = &hit { c.last.insert(key.clone(), r.clone()); }
        hit.or_else(|| c.last.get(&key).cloned())
    }
}

// ---------------------------------------------------------------- ffmpeg

pub(crate) fn tool(name: &str) -> Command {
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(format!("{name}.exe"))));
    let usual = PathBuf::from(format!("C:/Program Files/ffmpeg/bin/{name}.exe"));
    let in_path = std::env::var_os("PATH").is_some_and(|v| std::env::split_paths(&v).any(|d| d.join(format!("{name}.exe")).exists()));
    let exe = match beside.filter(|b| b.exists()) { Some(b) => b, None if !in_path && usual.exists() => usual, None => name.into() };
    let mut c = Command::new(exe);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no console window
    c
}
fn run(c: &mut Command) -> Res<Vec<u8>> {
    let o = c.output().map_err(|e| format!("ffmpeg could not start ({e}). Reading this file needs ffmpeg in PATH."))?;
    if o.status.success() && !o.stdout.is_empty() { return Ok(o.stdout) }
    let t = String::from_utf8_lossy(&o.stderr);
    Err(t.lines().last().filter(|l| !l.is_empty()).unwrap_or("nothing could be read").trim().to_string())
}

pub struct Info { pub w: u32, pub h: u32, pub seconds: f64, pub audio: bool }
pub fn probe(path: &Path) -> Res<Info> {
    let out = run(tool("ffprobe").args(["-v", "error", "-show_streams", "-show_format", "-of", "json"]).arg(path))?;
    let v: serde_json::Value = serde_json::from_slice(&out).map_err(err)?;
    let num = |x: &serde_json::Value| x.as_f64().or_else(|| x.as_str().and_then(|s| s.parse().ok()));
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    let kind = |k: &str| streams.iter().find(|s| s["codec_type"] == k && s["disposition"]["attached_pic"] != 1);
    let video = kind("video");
    let seconds = video.or(kind("audio")).and_then(|s| num(&s["duration"])).or_else(|| num(&v["format"]["duration"])).unwrap_or(0.0);
    let (mut w, mut h) = video.map_or((0, 0), |s| (num(&s["width"]).unwrap_or(0.0) as u32, num(&s["height"]).unwrap_or(0.0) as u32));
    // Phones store a rotation instead of turning the picture; ffmpeg applies it while decoding.
    let turn = video.and_then(|s| s["side_data_list"].as_array().and_then(|l| l.iter().find_map(|d| num(&d["rotation"])))).unwrap_or(0.0);
    if (turn.abs() as i32 % 180) == 90 { std::mem::swap(&mut w, &mut h) }
    Ok(Info { w, h, seconds, audio: kind("audio").is_some() })
}

fn premultiply(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4).filter(|p| p[3] < 255) {
        let a = p[3] as u32;
        for c in &mut p[..3] { *c = ((*c as u32 * a + 127) / 255) as u8 }
    }
}
/// PNG directly; JPEG and TIFF through ffmpeg.
pub fn image(path: &Path) -> Res<Pixmap> {
    let png = |d: &[u8]| -> Res<Pixmap> {
        let i = image::load_from_memory_with_format(d, image::ImageFormat::Png).map_err(err)?.into_rgba8();
        let size = tiny_skia::IntSize::from_wh(i.width(), i.height()).ok_or("empty image")?;
        let mut px = i.into_raw();
        premultiply(&mut px);
        Pixmap::from_vec(px, size).ok_or("image size".into())
    };
    if kind_of(path) == Kind::Image && ext(path) == "png" { return png(&std::fs::read(path).map_err(err)?) }
    png(&run(tool("ffmpeg").args(["-v", "error", "-i"]).arg(path).args(["-frames:v", "1", "-f", "image2pipe", "-pix_fmt", "rgba", "-c:v", "png", "-"]))?)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Image, Video, Sound, Other }
pub const IMAGES: [&str; 5] = ["png", "jpg", "jpeg", "tif", "tiff"];
pub const VIDEOS: [&str; 2] = ["mp4", "mov"];
pub const SOUNDS: [&str; 2] = ["mp3", "wav"];
fn ext(p: &Path) -> String { p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }
pub fn kind_of(p: &Path) -> Kind {
    let e = ext(p);
    if IMAGES.contains(&&*e) { Kind::Image } else if VIDEOS.contains(&&*e) { Kind::Video } else if SOUNDS.contains(&&*e) { Kind::Sound } else { Kind::Other }
}

// ---------------------------------------------------------------- video frames

/// Frames are counted at the document's frame rate, and decoded no larger than they are shown.
#[derive(Clone, PartialEq, Eq, Hash)]
struct VideoKey { path: PathBuf, fps: u32, w: u32, h: u32 }

struct Stream { key: VideoKey, next: usize, child: Child, used: u64 }
impl Stream {
    fn open(key: &VideoKey, at: usize) -> Option<Stream> {
        let fps = key.fps as f64 / 1000.0;
        let child = tool("ffmpeg").args(["-v", "error", "-ss", &format!("{:.4}", at as f64 / fps), "-i"]).arg(&key.path)
            .args(["-an", "-sn", "-vf", &format!("fps={fps},scale={}:{}", key.w, key.h), "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stderr(Stdio::null()).spawn().ok()?;
        Some(Stream { key: key.clone(), next: at, child, used: 0 })
    }
    fn read(&mut self) -> Option<Arc<Raster>> {
        let mut px = vec![0; (self.key.w * self.key.h * 4) as usize];
        self.child.stdout.as_mut()?.read_exact(&mut px).ok()?;
        premultiply(&mut px);
        self.next += 1;
        Some(Arc::new(Raster::of(self.key.w, self.key.h, px)))
    }
}
impl Drop for Stream { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

const CACHE: usize = 256 << 20;
#[derive(Default)]
struct Cache { map: HashMap<(VideoKey, usize), (Arc<Raster>, u64)>, last: HashMap<VideoKey, Arc<Raster>>, end: HashMap<VideoKey, usize>, tick: u64, bytes: usize }
impl Cache {
    fn get(&mut self, key: &VideoKey, k: usize) -> Option<Arc<Raster>> {
        let k = self.end.get(key).map_or(k, |e| k.min(e.saturating_sub(1)));
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(&(key.clone(), k)).map(|e| { e.1 = t; e.0.clone() })
    }
    fn put(&mut self, key: &VideoKey, k: usize, r: Arc<Raster>) {
        self.tick += 1;
        self.bytes += r.px.bytes();
        if let Some(o) = self.map.insert((key.clone(), k), (r, self.tick)) { self.bytes -= o.0.px.bytes() }
        while self.bytes > CACHE && self.map.len() > 2 {
            let Some(old) = self.map.iter().min_by_key(|e| e.1 .1).map(|e| e.0.clone()) else { break };
            if let Some(o) = self.map.remove(&old) { self.bytes -= o.0.px.bytes() }
        }
        if self.last.len() > 8 { self.last.clear() }
    }
}
fn cache() -> &'static Mutex<Cache> { static C: OnceLock<Mutex<Cache>> = OnceLock::new(); C.get_or_init(Default::default) }

fn decode(key: &VideoKey, k: usize) -> Option<Arc<Raster>> {
    static S: Mutex<Vec<Stream>> = Mutex::new(Vec::new());
    static N: AtomicUsize = AtomicUsize::new(0);
    if let Some(r) = lock(cache()).get(key, k) { return Some(r) }
    let mut streams = lock(&S);
    // Another thread may have decoded it while this one waited.
    if let Some(r) = lock(cache()).get(key, k) { return Some(r) }
    let i = match streams.iter().position(|s| s.key == *key) {
        Some(i) if (streams[i].next..streams[i].next + 48).contains(&k) => i,
        other => {
            if let Some(i) = other { streams.remove(i); }
            if streams.len() >= 3 { if let Some(i) = (0..streams.len()).min_by_key(|i| streams[*i].used) { streams.remove(i); } }
            streams.push(Stream::open(key, k)?);
            streams.len() - 1
        }
    };
    streams[i].used = N.fetch_add(1, Ordering::Relaxed) as u64;
    loop {
        let at = streams[i].next;
        match streams[i].read() {
            Some(r) => {
                lock(cache()).put(key, at, r.clone());
                if at == k { return Some(r) }
            }
            None => {
                // The stream is a little shorter than announced: its last picture stays.
                streams.remove(i);
                if at == 0 || !key.path.exists() { return None }
                let mut c = lock(cache());
                let known = c.end.get(key).copied();
                if known == Some(at) { return None }
                c.end.insert(key.clone(), at);
                if let Some(r) = c.get(key, at - 1) { return Some(r) }
                drop(c);
                let mut s = Stream::open(key, at - 1)?;
                let r = s.read()?;
                lock(cache()).put(key, at - 1, r.clone());
                return Some(r);
            }
        }
    }
}

type Request = (VideoKey, usize, egui::Context);
/// Decode in the background, a few frames ahead of the playhead.
fn ask(ctx: &egui::Context, key: &VideoKey, k: usize) {
    type Slot = (Mutex<Option<Request>>, Condvar);
    static SLOT: OnceLock<Arc<Slot>> = OnceLock::new();
    let slot = SLOT.get_or_init(|| {
        let s: Arc<Slot> = Default::default();
        let t = s.clone();
        std::thread::spawn(move || loop {
            let (key, k, ctx) = {
                let mut g = lock(&t.0);
                loop { match g.take() { Some(r) => break r, None => g = t.1.wait(g).unwrap_or_else(|e| e.into_inner()) } }
            };
            for i in 0..10 {
                let had = lock(cache()).get(&key, k + i).is_some();
                if decode(&key, k + i).is_none() { break }
                if i == 0 && !had { ctx.request_repaint() }
                if lock(&t.0).is_some() { break }
            }
        });
        s
    });
    *lock(&slot.0) = Some((key.clone(), k, ctx.clone()));
    slot.1.notify_one();
}

/// Apply Video: every n-th frame as a drawing the size of the document.
pub struct ApplyJob {
    pub obj: u32,
    pub done: Arc<AtomicUsize>,
    pub total: usize,
    pub cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Res<Vec<(usize, Arc<Raster>)>>>>>,
}
pub fn apply(p: &Project, col: usize, from: usize, to: usize, every: usize, ctx: egui::Context) -> Option<ApplyJob> {
    let c = p.columns.get(col)?;
    let (clip, p, every) = (c.clip.clone()?, p.clone(), every.max(1));
    let list: Vec<usize> = (from..=to).step_by(every).collect();
    let job = ApplyJob { obj: c.obj, done: Default::default(), total: list.len(), cancel: Default::default(), result: Default::default() };
    let (done, cancel, result) = (job.done.clone(), job.cancel.clone(), job.result.clone());
    std::thread::spawn(move || {
        let r = bake(&clip, &p, &list, &done, &cancel);
        *lock(&result) = Some(r);
        ctx.request_repaint();
    });
    Some(job)
}
fn bake(clip: &Clip, p: &Project, list: &[usize], done: &AtomicUsize, cancel: &AtomicBool) -> Res<Vec<(usize, Arc<Raster>)>> {
    let mut out: Vec<(usize, Arc<Raster>)> = vec![];
    for f in list {
        if cancel.load(Ordering::Relaxed) { return Err("cancelled".into()) }
        let r = clip.frame(p, *f).ok_or_else(|| format!("{} could not be read", clip.path.display()))?;
        let mut pm = crate::node_fx::blank(p.width, p.height);
        let (fw, fh) = clip.fit(p.width, p.height);
        let t = tiny_skia::Transform::from_row(fw / r.w as f32, 0.0, 0.0, fh / r.h as f32, (p.width as f32 - fw) / 2.0, (p.height as f32 - fh) / 2.0);
        if let Some((x, y, from)) = r.pixmap() { pm.draw_pixmap(x, y, from, &tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() }, t, None) }
        let r = Raster::of(p.width, p.height, pm.take());
        // A repeated picture becomes a hold.
        if out.last().is_none_or(|l| l.1.px != r.px) { out.push((*f, Arc::new(r))) }
        done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(out)
}
/// Replace the clip of a layer by editable drawings.
pub fn finish(p: &mut Project, obj: u32, list: Vec<(usize, Arc<Raster>)>) {
    let fps = p.fps;
    let Some(i) = p.column_of(obj) else { return };
    let Some(clip) = p.columns[i].clip.take() else { return };
    let level = p.columns[i].level;
    let Some(l) = p.levels.get_mut(&level) else { return };
    l.drawings.clear();
    let c = &mut p.columns[i];
    c.cells.clear();
    c.loops.clear();
    for (n, (f, r)) in list.into_iter().enumerate() {
        l.drawings.insert(n as u32 + 1, crate::model::Drawing::Raster(r));
        c.set(f, Some(n as u32 + 1));
    }
    c.set(clip.start + clip.len(fps), Some(crate::loop_tool::STOP));
}

// ---------------------------------------------------------------- sound

pub const RATE: usize = 48_000;
/// Interleaved stereo, and the loudest value of every hundredth of a second.
pub struct Pcm { pub data: Vec<i16>, pub peaks: Vec<u8> }
#[derive(Clone)]
enum State { Loading, Ready(Arc<Pcm>), Failed }

fn load_pcm(path: &Path) -> Res<Pcm> {
    let raw = run(tool("ffmpeg").args(["-v", "error", "-i"]).arg(path).args(["-vn", "-f", "s16le", "-ac", "2", "-ar", &RATE.to_string(), "-"]))?;
    let data: Vec<i16> = raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let peaks = data.chunks(RATE / 50).map(|c| (c.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) >> 7) as u8).collect();
    Ok(Pcm { data, peaks })
}
fn sounds() -> &'static Mutex<HashMap<PathBuf, State>> { static S: OnceLock<Mutex<HashMap<PathBuf, State>>> = OnceLock::new(); S.get_or_init(Default::default) }
/// Samples of a file, read in the background the first time they are asked for.
pub fn pcm(path: &Path, ctx: &egui::Context) -> Option<Arc<Pcm>> {
    let mut m = lock(sounds());
    match m.get(path) {
        Some(State::Ready(p)) => return Some(p.clone()),
        Some(_) => return None,
        None => {}
    }
    m.insert(path.into(), State::Loading);
    let (path, ctx) = (path.to_path_buf(), ctx.clone());
    std::thread::spawn(move || {
        let s = load_pcm(&path).map_or(State::Failed, |p| State::Ready(Arc::new(p)));
        lock(sounds()).insert(path, s);
        ctx.request_repaint();
    });
    None
}
pub fn pcm_now(path: &Path) -> Option<Arc<Pcm>> {
    if let Some(State::Ready(p)) = lock(sounds()).get(path) { return Some(p.clone()) }
    let p = Arc::new(load_pcm(path).ok()?);
    lock(sounds()).insert(path.into(), State::Ready(p.clone()));
    Some(p)
}
/// Every audible track between two frames (the last one included).
pub fn mix(p: &Project, from: usize, to: usize, get: impl Fn(&Path) -> Option<Arc<Pcm>>) -> Vec<i16> {
    let at = |f: usize| (f as f64 / p.fps.max(1.0) as f64 * RATE as f64) as i64;
    let (a, b) = (at(from), at(to + 1));
    let mut out = vec![0.0f32; ((b - a).max(0) * 2) as usize];
    for s in p.sounds.iter().filter(|s| !s.muted && s.volume > 0.0) {
        let Some(d) = get(&s.path) else { continue };
        let shift = (at(s.start) - a) * 2;
        let lo = shift.max(0);
        let hi = (shift + d.data.len() as i64).min(out.len() as i64);
        for i in lo..hi { out[i as usize] += d.data[(i - shift) as usize] as f32 * s.volume }
    }
    out.into_iter().map(|v| v.clamp(-32768.0, 32767.0) as i16).collect()
}
pub fn write_wav(path: &Path, data: &[i16]) -> Res<()> {
    let n = data.len() * 2;
    let mut f = Vec::with_capacity(44 + n);
    let u32s = |v: usize| (v as u32).to_le_bytes();
    f.extend(b"RIFF"); f.extend(u32s(36 + n)); f.extend(b"WAVEfmt "); f.extend(u32s(16));
    f.extend([1, 0, 2, 0]); f.extend(u32s(RATE)); f.extend(u32s(RATE * 4)); f.extend([4, 0, 16, 0]);
    f.extend(b"data"); f.extend(u32s(n));
    f.extend(data.iter().flat_map(|s| s.to_le_bytes()));
    std::fs::write(path, f).map_err(err)
}

/// Sound following the playback of the document.
#[derive(Default)]
pub struct Playback { out: Option<(Output, usize, f64, f32)> }
impl Playback {
    /// Called every frame: starts, stops and catches up after a jump or a loop.
    pub fn follow(&mut self, ctx: &egui::Context, p: &Project, frame: usize, playing: bool, forward: bool) {
        if !playing || !forward || p.sounds.iter().all(|s| s.muted) { self.out = None; return }
        let now = ctx.input(|i| i.time);
        if let Some((_, f, t, fps)) = &self.out {
            let expected = *f as f64 + (now - t) * p.fps as f64;
            if *fps == p.fps && (expected - frame as f64).abs() < (p.fps as f64 * 0.2).max(2.0) { return }
        }
        self.out = None;
        let end = p.play_range().1;
        if frame > end { return }
        let data = mix(p, frame, end, |f| pcm(f, ctx));
        if let Some(o) = Output::play(data) { self.out = Some((o, frame, now, p.fps)) }
    }
}

#[cfg(windows)]
mod device {
    use windows_sys::Win32::Media::Audio::*;
    /// One buffer handed to the default sound device. Dropping it stops the sound.
    pub struct Output { h: HWAVEOUT, head: Box<WAVEHDR>, _data: Vec<i16> }
    const SIZE: u32 = std::mem::size_of::<WAVEHDR>() as u32;
    impl Output {
        pub fn play(mut data: Vec<i16>) -> Option<Output> {
            if data.is_empty() { return None }
            let f = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: super::RATE as u32, nAvgBytesPerSec: super::RATE as u32 * 4, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
            let mut h: HWAVEOUT = std::ptr::null_mut();
            let mut head = Box::new(WAVEHDR { lpData: data.as_mut_ptr() as *mut u8, dwBufferLength: (data.len() * 2) as u32, dwBytesRecorded: 0, dwUser: 0, dwFlags: 0, dwLoops: 0, lpNext: std::ptr::null_mut(), reserved: 0 });
            // SAFETY: the buffer and its header live in Output, which resets the device before freeing them.
            unsafe {
                if waveOutOpen(&mut h, u32::MAX, &f, 0, 0, 0) != 0 { return None }
                if waveOutPrepareHeader(h, &mut *head, SIZE) != 0 || waveOutWrite(h, &mut *head, SIZE) != 0 { waveOutClose(h); return None }
            }
            Some(Output { h, head, _data: data })
        }
    }
    impl Drop for Output {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by `play` and is closed only here.
            unsafe { waveOutReset(self.h); waveOutUnprepareHeader(self.h, &mut *self.head, SIZE); waveOutClose(self.h); }
        }
    }
}
#[cfg(not(windows))]
mod device { pub struct Output; impl Output { pub fn play(_: Vec<i16>) -> Option<Output> { None } } }
use device::Output;

/// Files referred to by a scene that moved are looked for next to it. Returns what is still missing.
pub fn relocate(p: &mut Project, scene: &Path) -> BTreeSet<PathBuf> {
    let mut lost = BTreeSet::new();
    let dir = scene.parent().unwrap_or(scene).to_path_buf();
    for path in p.columns.iter_mut().filter_map(|c| c.clip.as_mut().map(|c| &mut c.path)).chain(p.sounds.iter_mut().map(|s| &mut s.path)) {
        if path.exists() { continue }
        match path.file_name().map(|n| dir.join(n)).filter(|f| f.exists()) { Some(f) => *path = f, None => { lost.insert(path.clone()); } }
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("t2rs-media-{n}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn make(args: &[&str], out: &Path) { assert!(tool("ffmpeg").args(["-y", "-v", "error"]).args(args).arg(out).output().unwrap().status.success(), "{out:?}") }
    fn have() -> bool { tool("ffmpeg").arg("-version").output().is_ok() }
    fn project() -> Project { let mut p = Project::new(); (p.width, p.height, p.fps) = (64, 64, 10.0); p }
    #[test]
    fn kinds_are_recognised() {
        for (f, k) in [("a.PNG", Kind::Image), ("b.jpeg", Kind::Image), ("c.tif", Kind::Image), ("d.MOV", Kind::Video), ("e.mp4", Kind::Video), ("f.mp3", Kind::Sound), ("g.wav", Kind::Sound), ("h.abr", Kind::Other)] { assert_eq!(kind_of(Path::new(f)), k, "{f}") }
    }
    #[test]
    fn images_decode_in_every_format() {
        if !have() { return }
        let d = dir("img");
        for e in ["png", "jpg", "tiff"] {
            let f = d.join(format!("é x.{e}"));
            make(&["-f", "lavfi", "-i", "color=c=0x2060c0:s=20x10", "-frames:v", "1"], &f);
            let p = image(&f).unwrap();
            let c = p.pixel(10, 5).unwrap();
            assert_eq!((p.width(), p.height()), (20, 10), "{e}");
            assert!(c.blue().abs_diff(0xc0) < 8 && c.red().abs_diff(0x20) < 8 && c.alpha() == 255, "{e} {c:?}");
        }
        std::fs::write(d.join("bad.jpg"), b"nope").unwrap();
        assert!(image(&d.join("bad.jpg")).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn video_is_locked_renders_and_becomes_drawings() {
        if !have() { return }
        let d = dir("vid");
        for (e, codec) in [("mp4", "libx264"), ("mov", "mjpeg")] {
            let f = d.join(format!("clip.{e}"));
            // Ten frames, each brighter than the one before, twice as wide as high, with sound.
            make(&["-f", "lavfi", "-i", "color=c=black:s=80x40:r=10:d=1", "-f", "lavfi", "-i", "sine=f=440:d=1", "-vf", "geq=lum='16+N*20':cb=128:cr=128", "-c:v", codec, "-pix_fmt", "yuvj420p", "-shortest"], &f);
            let i = probe(&f).unwrap();
            assert!((i.w, i.h, i.audio) == (80, 40, true) && (i.seconds - 1.0).abs() < 0.15, "{} {}x{}", i.seconds, i.w, i.h);
            let mut p = project();
            p.remove_column(0);
            let c = p.add_video("clip", Clip { path: f.clone(), start: 2, seconds: i.seconds, w: i.w, h: i.h });
            assert!(p.len() >= 11);
            assert!(p.ensure_drawing(c, 4, true).is_none() && p.new_drawing(c, 4).is_none(), "a clip cannot be drawn on");
            let lum = |p: &Project, f: usize, y: u32| crate::render::render_frame(p, f, 1.0, false).pixel(32, y).unwrap();
            let (a, b) = (lum(&p, 2, 32).red(), lum(&p, 9, 32).red());
            assert!(b > a + 60, "{e}: frames follow the timeline {a} {b}");
            assert_eq!(lum(&p, 2, 4).alpha(), 0, "fitted, with nothing above and below");
            assert_eq!(lum(&p, 1, 32).alpha(), 0);
            // Backwards, then again: seeking gives the same pictures.
            assert_eq!(lum(&p, 2, 32).red(), a);
            let n = p.columns[c].clip.as_ref().unwrap().len(p.fps);
            let job = apply(&p, c, 2, 2 + n - 1, 1, Default::default()).unwrap();
            while lock(&job.result).is_none() { std::thread::sleep(std::time::Duration::from_millis(5)) }
            let list = lock(&job.result).take().unwrap().unwrap();
            assert!(list.len() >= 9, "{}", list.len());
            finish(&mut p, job.obj, list);
            assert!(p.columns[c].clip.is_none() && p.ensure_drawing(c, 4, false).is_some());
            assert!(lum(&p, 9, 32).red().abs_diff(b) < 4 && lum(&p, 2, 32).red().abs_diff(a) < 4, "{e}: the drawings show the same pictures");
            assert_eq!(lum(&p, 2 + n, 32).alpha(), 0, "and end where the clip ended");
        }
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn sounds_decode_and_mix() {
        if !have() { return }
        let d = dir("snd");
        for e in ["mp3", "wav"] {
            let f = d.join(format!("s.{e}"));
            make(&["-f", "lavfi", "-i", "sine=f=440:d=1"], &f);
            let i = probe(&f).unwrap();
            assert!(i.audio && (i.seconds - 1.0).abs() < 0.1);
            let pcm = load_pcm(&f).unwrap();
            assert!((pcm.data.len() as i64 / 2 - RATE as i64).abs() < 4000 && pcm.peaks.iter().any(|p| *p > 10), "{e}");
            let mut p = project();
            p.sounds.push(Sound { id: 1, name: "s".into(), path: f.clone(), start: 5, seconds: 1.0, volume: 1.0, muted: false });
            let m = mix(&p, 0, 9, pcm_now);
            assert_eq!(m.len(), RATE * 2);
            let loud = |s: &[i16]| s.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!(loud(&m[..RATE - 10]) == 0 && loud(&m[RATE + 4000..]) > 1000, "{e} starts where it was placed");
            p.sounds[0].muted = true;
            assert_eq!(loud(&mix(&p, 0, 9, pcm_now)), 0);
            p.sounds[0].muted = false;
            let w = d.join("mix.wav");
            write_wav(&w, &m).unwrap();
            assert!((probe(&w).unwrap().seconds - 1.0).abs() < 0.01);
        }
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Needs a sound device: plays a tenth of a second of silence.
    #[test]
    #[ignore]
    fn the_sound_device_opens() { assert!(Output::play(vec![0; RATE / 5]).is_some()) }
    #[test]
    fn moved_files_are_found_next_to_the_scene() {
        let d = dir("move");
        std::fs::write(d.join("a.wav"), b"x").unwrap();
        let mut p = project();
        for n in ["a.wav", "gone.wav"] { p.sounds.push(Sound { id: 1, name: n.into(), path: PathBuf::from("Z:/nowhere").join(n), start: 0, seconds: 1.0, volume: 1.0, muted: false }) }
        assert_eq!(relocate(&mut p, &d.join("s.t2rs")).len(), 1);
        assert_eq!(p.sounds[0].path, d.join("a.wav"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
