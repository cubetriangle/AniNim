//! Project files and export.
use crate::model::Project;
use crate::render::render_frame;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

type Res<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String { e.to_string() }

/// A scene file: `.anm`, or `.t2rs` from before.
pub fn is_scene(p: &Path) -> bool { p.extension().and_then(|e| e.to_str()).is_some_and(|e| crate::assoc::EXTENSIONS.contains(&e.to_lowercase().as_str())) }

/// A project is a zip: one JSON document, and the drawings it names (see `store`).
pub fn save(p: &Project, path: &Path) -> Res<()> {
    let (text, files) = crate::store::write(p)?;
    let png = thumbnail(p);
    // Write beside the target first, under a name no other save uses, and only take its place once
    // everything is on the disk: a save that fails, or is cut short, leaves the previous file whole.
    let tmp = path.with_extension(format!("anm.{}-{}.tmp", std::process::id(), crate::model::new_uid()));
    let done = write_scene(p, &tmp, &text, &files, png.as_deref()).and_then(|_| std::fs::rename(&tmp, path).map_err(err));
    if done.is_err() { let _ = std::fs::remove_file(&tmp); }
    done
}
fn write_scene(p: &Project, to: &Path, text: &[u8], files: &std::collections::BTreeMap<String, Arc<Vec<u8>>>, png: Option<&[u8]>) -> Res<()> {
    let f = zip_scene(p, std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(to).map_err(err)?), text, files, png)?;
    f.into_inner().map_err(err)?.sync_all().map_err(err)
}
/// What a browser saves: the same file, with the sounds in it (it knows no other place for them),
/// under a name it accepts.
pub const PACKED: &str = "zip";
pub fn is_packed(p: &Path) -> bool { p.extension().is_some_and(|e| e.eq_ignore_ascii_case(PACKED)) }
const MEDIA: &str = "media/";
#[cfg(any(target_arch = "wasm32", test))]
pub fn pack(p: &Project) -> Res<Vec<u8>> {
    let (text, mut files) = crate::store::write(p)?;
    for s in &p.sounds {
        let Some(n) = s.path.strip_prefix(crate::web::ROOT).ok().and_then(|n| n.to_str()) else { continue };
        if let Ok(b) = crate::web::read(&s.path) { files.insert(format!("{MEDIA}{}", n.replace('\\', "/")), Arc::new(b)); }
    }
    Ok(zip_scene(p, std::io::Cursor::new(vec![]), &text, &files, thumbnail(p).as_deref())?.into_inner())
}
/// The place on this computer of a sound that came inside a scene, by its name there.
fn media_place(name: &str) -> Option<PathBuf> {
    let (n, file) = name.split_once('/')?;
    // Nothing but a number, then a plain name: it never leaves the folder.
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) || Path::new(file).file_name()? != file || file.contains(['\\', ':']) { return None }
    Some(crate::prefs::data_dir()?.join("media").join(n).join(file))
}
/// Where a sound saved in a browser is on this computer.
pub fn unpacked(p: &Path) -> Option<PathBuf> { media_place(p.strip_prefix(crate::web::ROOT).ok()?.to_str()?.replace('\\', "/").as_str()) }
#[cfg(not(target_arch = "wasm32"))]
fn unpack_media(name: &str, data: Vec<u8>) {
    let Some(to) = media_place(name).filter(|t| !t.exists()) else { return };
    if let Some(d) = to.parent() { let _ = std::fs::create_dir_all(d); }
    let _ = std::fs::write(to, data);
}
#[cfg(target_arch = "wasm32")]
fn unpack_media(name: &str, data: Vec<u8>) { crate::web::put_sound(&Path::new(crate::web::ROOT).join(name), data) }
fn zip_scene<W: Write + std::io::Seek>(p: &Project, to: W, text: &[u8], files: &std::collections::BTreeMap<String, Arc<Vec<u8>>>, png: Option<&[u8]>) -> Res<W> {
    let packed = zip::write::SimpleFileOptions::default();
    // Drawings and the preview are compressed already.
    let stored = packed.compression_method(zip::CompressionMethod::Stored);
    let mut z = zip::ZipWriter::new(to);
    z.start_file("project.json", packed).map_err(err)?;
    z.write_all(text).map_err(err)?;
    // A small picture and the facts the splash screen lists, readable without loading the scene.
    if let Some(png) = png {
        z.start_file("preview.png", stored).map_err(err)?;
        z.write_all(png).map_err(err)?;
    }
    z.start_file("info.json", packed).map_err(err)?;
    z.write_all(serde_json::json!({ "name": p.name, "fps": p.fps, "width": p.width, "height": p.height }).to_string().as_bytes()).map_err(err)?;
    for (name, b) in files {
        z.start_file(name.as_str(), stored).map_err(err)?;
        z.write_all(b).map_err(err)?;
    }
    z.finish().map_err(err)
}

/// Width of the preview stored in a scene.
const THUMB: f32 = 240.0;
/// First frame played, with its paper, small.
fn thumbnail(p: &Project) -> Option<Vec<u8>> {
    let k = (THUMB / p.width.max(1) as f32).min(1.0);
    render_frame(p, p.play_range().0, k, true).encode_png().ok()
}
/// What the splash screen shows of a scene: its preview (PNG), frame rate and name. Scenes saved
/// before previews existed give their name and frame rate only, read from the scene itself.
pub struct Peek { pub png: Option<Vec<u8>>, pub fps: f32, pub name: String }
pub fn peek(path: &Path) -> Res<Peek> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).map_err(err)?).map_err(err)?;
    let mut read = |n: &str| -> Option<Vec<u8>> { let mut v = vec![]; z.by_name(n).ok()?.take(64 << 20).read_to_end(&mut v).ok()?; Some(v) };
    let png = read("preview.png");
    let info = read("info.json").and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok());
    let (fps, name) = match info {
        Some(v) => (v["fps"].as_f64().unwrap_or(24.0) as f32, v["name"].as_str().unwrap_or_default().to_string()),
        None => {
            let v: serde_json::Value = serde_json::from_slice(&read("project.json").ok_or("no scene inside")?).map_err(err)?;
            (v["fps"].as_f64().unwrap_or(24.0) as f32, v["name"].as_str().unwrap_or_default().to_string())
        }
    };
    Ok(Peek { png, fps, name })
}

pub fn load(path: &Path) -> Res<Project> {
    let mut p = open(path)?;
    p.graph.modernize();
    p.graph.settle();
    Ok(p)
}
/// The scene as it is in the file.
fn open(path: &Path) -> Res<Project> {
    #[cfg(target_arch = "wasm32")]
    let file = std::io::Cursor::new(crate::web::read(path)?);
    #[cfg(not(target_arch = "wasm32"))]
    let file = std::io::BufReader::new(std::fs::File::open(path).map_err(err)?);
    let mut z = zip::ZipArchive::new(file).map_err(err)?;
    let mut text = vec![];
    z.by_name("project.json").map_err(err)?.read_to_end(&mut text).map_err(err)?;
    let names: Vec<String> = z.file_names().filter(|n| n.starts_with(crate::store::DIR) && !n.ends_with('/')).map(Into::into).collect();
    let mut files = vec![];
    for n in names {
        let mut b = vec![];
        z.by_name(&n).map_err(err)?.read_to_end(&mut b).map_err(err)?;
        files.push((n, b));
    }
    let media: Vec<String> = z.file_names().filter(|n| n.starts_with(MEDIA) && !n.ends_with('/')).map(Into::into).collect();
    for n in media {
        let mut b = vec![];
        z.by_name(&n).map_err(err)?.read_to_end(&mut b).map_err(err)?;
        unpack_media(&n[MEDIA.len()..], b);
    }
    let mut p: Project = crate::store::read(&text, files)?;
    p.split_palette();
    Ok(p)
}

/// What an export writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format { PngSequence, JpegSequence, TiffSequence, Gif, Mp4, Mov, WebM }
impl Format {
    pub const ALL: [Format; 7] = [Format::PngSequence, Format::JpegSequence, Format::TiffSequence, Format::Gif, Format::Mp4, Format::Mov, Format::WebM];
    pub fn name(self) -> &'static str {
        match self {
            Format::PngSequence => "PNG sequence", Format::JpegSequence => "JPEG sequence", Format::TiffSequence => "TIFF sequence",
            Format::Gif => "Animated GIF", Format::Mp4 => "MP4 video", Format::Mov => "QuickTime ProRes", Format::WebM => "WebM video",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Format::PngSequence => "One lossless picture per frame, with transparency. The usual hand-off for compositing.",
            Format::JpegSequence => "One small picture per frame, without transparency. Good for previews and review.",
            Format::TiffSequence => "One lossless picture per frame, with transparency, for print and photo tools.",
            Format::Gif => "A looping animation for the web: 256 colours, transparency on or off.",
            Format::Mp4 => "H.264 or H.265 video with sound, for playing and sharing anywhere.",
            Format::Mov => "ProRes video for editing: 422 HQ, or 4444 with transparency.",
            Format::WebM => "VP9 video with sound, transparency possible, for browsers.",
        }
    }
    pub fn ext(self) -> &'static str {
        match self { Format::PngSequence => "png", Format::JpegSequence => "jpg", Format::TiffSequence => "tif", Format::Gif => "gif", Format::Mp4 => "mp4", Format::Mov => "mov", Format::WebM => "webm" }
    }
    pub fn sequence(self) -> bool { matches!(self, Format::PngSequence | Format::JpegSequence | Format::TiffSequence) }
    pub fn video(self) -> bool { matches!(self, Format::Mp4 | Format::Mov | Format::WebM) }
    /// Whether the format can keep transparency.
    pub fn alpha(self) -> bool { !matches!(self, Format::JpegSequence | Format::Mp4) }
    pub fn needs_ffmpeg(self) -> bool { matches!(self, Format::JpegSequence | Format::Mp4 | Format::Mov | Format::WebM) }
}

/// Which frames are written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Frames { All, Play, Custom(usize, usize) }
/// Straight alpha is what nearly every program expects; premultiplied suits some compositors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AlphaMode { Straight, Premultiplied }
/// Colour space written into the files.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tag { Project, Srgb, DisplayP3, Rec709, Untagged }
impl Tag {
    pub const ALL: [Tag; 5] = [Tag::Project, Tag::Srgb, Tag::DisplayP3, Tag::Rec709, Tag::Untagged];
    pub fn name(self) -> &'static str {
        match self { Tag::Project => "As the scene", Tag::Srgb => "sRGB", Tag::DisplayP3 => "Display P3", Tag::Rec709 => "Rec. 709", Tag::Untagged => "Untagged" }
    }
    fn profile(self, p: &Project) -> Option<crate::model::Profile> {
        use crate::model::Profile;
        match self { Tag::Project => Some(p.profile), Tag::Srgb => Some(Profile::Srgb), Tag::DisplayP3 => Some(Profile::DisplayP3), Tag::Rec709 => Some(Profile::Rec709), Tag::Untagged => None }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PngLevel { Fast, Default, Best }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Codec { H264, H265 }
/// Encoder speed against file size, for H.264 / H.265.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Speed { Ultrafast, Fast, Medium, Slow, Veryslow }
impl Speed {
    pub const ALL: [Speed; 5] = [Speed::Ultrafast, Speed::Fast, Speed::Medium, Speed::Slow, Speed::Veryslow];
    /// The encoder preset, as x264 and x265 both name it.
    pub fn x264(self) -> &'static str {
        match self { Speed::Ultrafast => "ultrafast", Speed::Fast => "fast", Speed::Medium => "medium", Speed::Slow => "slow", Speed::Veryslow => "veryslow" }
    }
}
/// How the video's size is decided: a constant quality, or a target bitrate.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rate { Crf, Bitrate }
/// Colour resolution of the video: 4:2:0 plays everywhere, 4:4:4 keeps thin coloured lines sharp.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chroma { Yuv420, Yuv444 }
impl Chroma { pub fn pix_fmt(self) -> &'static str { match self { Chroma::Yuv420 => "yuv420p", Chroma::Yuv444 => "yuv444p" } } }

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub format: Format,
    /// Size against the scene's, 1 = the scene's resolution.
    pub scale: f32,
    pub transparent: bool,
    pub path: PathBuf,
    pub frames: Frames,
    /// Every n-th frame.
    pub step: usize,
    pub fps: f32,
    pub audio: bool,
    /// Advanced settings shown in the dialog.
    pub advanced: bool,
    pub tag: Tag,
    pub alpha: AlphaMode,
    /// Supersampling: each pixel is the average of samples × samples rendered ones.
    pub samples: u32,
    /// Render layers hidden in the viewer too.
    pub hidden: bool,
    /// Sequences: what goes between the name and the number, how many digits, and whether the
    /// number is the frame's own (otherwise 1, 2, 3…).
    pub sep: String,
    pub digits: usize,
    pub frame_numbers: bool,
    /// Sequences: one per visible layer, each in its own set of files.
    pub per_layer: bool,
    pub overwrite: bool,
    pub png: PngLevel,
    pub tiff_deflate: bool,
    /// 1..100
    pub jpeg_quality: u32,
    pub gif_loop: bool,
    /// 1 (best colours) ..= 30 (fastest)
    pub gif_speed: i32,
    pub codec: Codec,
    /// Constant quality, lower is better: 0..=51.
    pub crf: u32,
    pub speed: Speed,
    pub rate: Rate,
    /// Target bitrate, in megabits per second, when `rate` is `Bitrate`.
    pub mbps: f32,
    pub chroma: Chroma,
    /// AAC sound bitrate, in kilobits per second.
    pub audio_kbps: u32,
}
impl ExportOptions {
    pub fn new(p: &Project) -> Self {
        ExportOptions {
            format: Format::PngSequence, scale: 1.0, transparent: p.background[3] == 0, path: PathBuf::new(), frames: Frames::Play, step: 1, fps: p.fps, audio: true,
            advanced: false, tag: Tag::Project, alpha: AlphaMode::Straight, samples: 1, hidden: false,
            sep: ".".into(), digits: 4, frame_numbers: true, per_layer: false, overwrite: true,
            png: PngLevel::Default, tiff_deflate: true, jpeg_quality: 92, gif_loop: true, gif_speed: 10, codec: Codec::H264, crf: 18, speed: Speed::Medium,
            rate: Rate::Crf, mbps: 12.0, chroma: Chroma::Yuv420, audio_kbps: 192,
        }
    }
    /// The frames written, 0-based, in order.
    pub fn frame_list(&self, p: &Project) -> Vec<usize> {
        let last = p.len().max(1) - 1;
        let (a, b) = match self.frames {
            Frames::All => (0, last),
            Frames::Play => p.play_range(),
            Frames::Custom(a, b) => (a, b.min(last)),
        };
        if a > b { return vec![] }
        (a..=b).step_by(self.step.max(1)).collect()
    }
    /// Size of the pictures written.
    pub fn size(&self, p: &Project) -> (u32, u32) {
        (((p.width as f32 * self.scale) as u32).max(1), ((p.height as f32 * self.scale) as u32).max(1))
    }
    /// Whether the pictures keep their transparency.
    pub fn keeps_alpha(&self) -> bool { self.transparent && self.format.alpha() }
    /// Sound goes with video only, and only while the frames keep their timing.
    pub fn sound(&self, p: &Project) -> bool {
        self.audio && self.format.video() && self.step == 1 && (self.fps - p.fps).abs() < 1e-3 && p.sounds.iter().any(|s| !s.muted)
    }
    /// Name of one picture of a sequence; `i` counts the pictures written, from 0.
    pub fn file(&self, stem: &Path, frame: usize, i: usize) -> PathBuf {
        let n = if self.frame_numbers { frame + 1 } else { i + 1 };
        PathBuf::from(format!("{}{}{:0w$}.{}", stem.display(), self.sep, n, self.format.ext(), w = self.digits.clamp(1, 9)))
    }
    /// Layers written, each with the name its files get, or the whole scene.
    fn passes(&self, p: &Project) -> Vec<(Option<usize>, String)> {
        if !(self.per_layer && self.format.sequence()) { return vec![(None, String::new())] }
        let mut seen: Vec<String> = vec![];
        (0..p.columns.len()).filter(|c| self.hidden || p.columns[*c].visible).map(|c| {
            let raw = p.levels.get(&p.columns[c].level).map_or_else(|| format!("Layer{}", c + 1), |l| l.name.clone());
            let mut n: String = raw.chars().map(|ch| if ch.is_alphanumeric() || ch == '-' || ch == '_' { ch } else { '_' }).collect();
            if n.is_empty() || seen.contains(&n) { n = format!("{n}{}", c + 1) }
            seen.push(n.clone());
            (Some(c), n)
        }).collect()
    }
    /// Why the export cannot run as set, if it cannot.
    pub fn problem(&self, p: &Project) -> Option<String> {
        if self.frame_list(p).is_empty() { return Some("No frame to export in this range.".into()) }
        if self.path.as_os_str().is_empty() { return Some("Choose where to save.".into()) }
        if self.path.parent().is_some_and(|d| !d.as_os_str().is_empty() && !d.is_dir()) { return Some("The destination folder does not exist.".into()) }
        if self.format.needs_ffmpeg() && !have_ffmpeg() {
            return Some(format!("{} needs ffmpeg, which was not found.", self.format.name()));
        }
        if !self.overwrite {
            // The first and last files tell, without looking at every one each time.
            let t = self.targets(p);
            let hit = [t.first(), t.last()].into_iter().flatten().find(|f| f.exists()).map(|f| format!("{} already exists.", f.display()));
            if hit.is_some() { return hit }
        }
        None
    }
    /// How many pictures the export draws: as many files for a sequence, frames otherwise.
    pub fn targets_count(&self, p: &Project) -> usize { self.frame_list(p).len() * self.passes(p).len() }
    /// Every file the export writes.
    pub fn targets(&self, p: &Project) -> Vec<PathBuf> {
        if !self.format.sequence() { return vec![self.path.clone()] }
        let frames = self.frame_list(p);
        self.passes(p).iter().flat_map(|(_, n)| {
            let stem = self.stem(n);
            frames.iter().enumerate().map(|(i, f)| self.file(&stem, *f, i)).collect::<Vec<_>>()
        }).collect()
    }
    fn stem(&self, layer: &str) -> PathBuf {
        let s = self.path.with_extension("");
        if layer.is_empty() { s } else { PathBuf::from(format!("{}_{layer}", s.display())) }
    }
}

/// Whether ffmpeg can be started; asked once.
pub fn have_ffmpeg() -> bool {
    static HAVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAVE.get_or_init(|| crate::media::tool("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success()))
}

/// Export running on its own thread.
pub struct Job {
    pub done: Arc<AtomicUsize>,
    pub total: usize,
    pub cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Res<String>>>>,
}

pub fn export(p: Project, o: ExportOptions) -> Job {
    let total = o.targets_count(&p);
    let job = Job { done: Default::default(), total, cancel: Default::default(), result: Default::default() };
    let (done, cancel, result) = (job.done.clone(), job.cancel.clone(), job.result.clone());
    crate::web::spawn(move || {
        let r = run(&p, &o, &done, &cancel);
        if let Ok(mut g) = result.lock() { *g = Some(r) }
    });
    job
}

/// Add the cICP chunk, which states the colour space, right after the header.
fn tag_png(png: &[u8], profile: crate::model::Profile) -> Vec<u8> {
    const HEAD: usize = 8 + 25;
    if png.len() < HEAD { return png.to_vec() }
    let (primaries, transfer) = profile.code();
    let body = [b'c', b'I', b'C', b'P', primaries, transfer, 0, 1];
    let mut crc = flate2::Crc::new();
    crc.update(&body);
    [&png[..HEAD], &[0, 0, 0, 4], &body, &crc.sum().to_be_bytes(), &png[HEAD..]].concat()
}

/// One frame as written: rendered larger and averaged down when supersampled.
pub fn render_out(p: &Project, o: &ExportOptions, f: usize) -> tiny_skia::Pixmap {
    let n = o.samples.clamp(1, 4);
    let pm = crate::render::render_out(p, f, o.scale * n as f32, o.keeps_alpha());
    if n == 1 { return pm }
    let (w, h) = o.size(p);
    let mut out = crate::node_fx::blank(w, h);
    let (src, sw, sh) = (pm.data(), pm.width(), pm.height());
    let d = out.data_mut();
    for y in 0..h {
        for x in 0..w {
            let (mut acc, mut k) = ([0u32; 4], 0u32);
            for sy in (y * n)..((y + 1) * n).min(sh) {
                for sx in (x * n)..((x + 1) * n).min(sw) {
                    let i = ((sy * sw + sx) * 4) as usize;
                    for c in 0..4 { acc[c] += src[i + c] as u32 }
                    k += 1;
                }
            }
            let i = ((y * w + x) * 4) as usize;
            for c in 0..4 { d[i + c] = ((acc[c] + k / 2) / k.max(1)) as u8 }
        }
    }
    out
}
/// Pixels as stored in a file: RGBA with straight or premultiplied alpha, or RGB.
fn bytes(pm: &tiny_skia::Pixmap, alpha: Option<AlphaMode>) -> Vec<u8> {
    match alpha {
        Some(AlphaMode::Premultiplied) => pm.data().to_vec(),
        Some(AlphaMode::Straight) => pm.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect(),
        // Opaque: the background is already under everything.
        None => pm.data().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
    }
}
fn png_file(pm: &tiny_skia::Pixmap, o: &ExportOptions, tag: Option<crate::model::Profile>) -> Res<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let alpha = o.keeps_alpha().then_some(o.alpha);
    let mut v = vec![];
    let level = match o.png { PngLevel::Fast => CompressionType::Fast, PngLevel::Default => CompressionType::Default, PngLevel::Best => CompressionType::Best };
    let kind = if alpha.is_some() { image::ExtendedColorType::Rgba8 } else { image::ExtendedColorType::Rgb8 };
    PngEncoder::new_with_quality(&mut v, level, FilterType::Adaptive).write_image(&bytes(pm, alpha), pm.width(), pm.height(), kind).map_err(err)?;
    Ok(match tag { Some(t) => tag_png(&v, t), None => v })
}
/// Baseline TIFF: one strip, 8 bits per channel, uncompressed or Deflate.
pub fn tiff_file(pm: &tiny_skia::Pixmap, alpha: Option<AlphaMode>, deflate: bool) -> Res<Vec<u8>> {
    let (w, h) = (pm.width(), pm.height());
    let raw = bytes(pm, alpha);
    let data = if deflate {
        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
        z.write_all(&raw).map_err(err)?;
        z.finish().map_err(err)?
    } else { raw };
    let spp: u16 = if alpha.is_some() { 4 } else { 3 };
    // Header, then the pixels, then the values too long for a tag, then the directory.
    let mut f = b"II*\0".to_vec();
    f.extend(0u32.to_le_bytes());
    let strip = f.len() as u32;
    f.extend(&data);
    if f.len() % 2 == 1 { f.push(0) }
    let bps = f.len() as u32;
    for _ in 0..spp { f.extend(8u16.to_le_bytes()) }
    let res = f.len() as u32;
    f.extend(72u32.to_le_bytes());
    f.extend(1u32.to_le_bytes());
    let ifd = f.len() as u32;
    f[4..8].copy_from_slice(&ifd.to_le_bytes());
    // (tag, type, count, value): type 3 short, 4 long, 5 rational.
    let mut tags: Vec<(u16, u16, u32, u32)> = vec![
        (256, 4, 1, w), (257, 4, 1, h), (258, 3, spp as u32, bps), (259, 3, 1, if deflate { 8 } else { 1 }), (262, 3, 1, 2),
        (273, 4, 1, strip), (277, 3, 1, spp as u32), (278, 4, 1, h), (279, 4, 1, data.len() as u32),
        (282, 5, 1, res), (283, 5, 1, res), (284, 3, 1, 1), (296, 3, 1, 2),
    ];
    // Extra sample: 1 associated (premultiplied), 2 unassociated (straight) alpha.
    if let Some(a) = alpha { tags.push((338, 3, 1, if a == AlphaMode::Premultiplied { 1 } else { 2 })) }
    f.extend((tags.len() as u16).to_le_bytes());
    for (t, ty, n, v) in tags {
        f.extend(t.to_le_bytes());
        f.extend(ty.to_le_bytes());
        f.extend(n.to_le_bytes());
        // Short values sit at the start of the field.
        if ty == 3 && n == 1 { f.extend((v as u16).to_le_bytes()); f.extend([0, 0]) } else { f.extend(v.to_le_bytes()) }
    }
    f.extend(0u32.to_le_bytes());
    Ok(f)
}

fn run(p: &Project, o: &ExportOptions, done: &AtomicUsize, cancel: &AtomicBool) -> Res<String> {
    let stopped = || cancel.load(Ordering::Relaxed);
    let cancelled = || Err::<String, String>("export cancelled".into());
    let frames = o.frame_list(p);
    if frames.is_empty() { return Err("no frame to export".into()) }
    let tag = o.tag.profile(p);
    let mut scene = p.clone();
    if o.hidden { for c in &mut scene.columns { c.visible = true } }
    match o.format {
        Format::PngSequence | Format::TiffSequence | Format::JpegSequence => {
            let mut written = 0;
            for (only, name) in o.passes(&scene) {
                let mut q = scene.clone();
                if let Some(c) = only { for (i, col) in q.columns.iter_mut().enumerate() { col.visible = i == c } }
                let stem = o.stem(&name);
                if o.format == Format::JpegSequence {
                    written += jpeg_sequence(&q, o, &frames, &stem, done, cancel)?;
                    continue;
                }
                for (i, f) in frames.iter().enumerate() {
                    if stopped() { return cancelled() }
                    let pm = render_out(&q, o, *f);
                    let data = if o.format == Format::PngSequence { png_file(&pm, o, tag)? } else { tiff_file(&pm, o.keeps_alpha().then_some(o.alpha), o.tiff_deflate)? };
                    std::fs::write(o.file(&stem, *f, i), data).map_err(err)?;
                    done.fetch_add(1, Ordering::Relaxed);
                    written += 1;
                }
            }
            Ok(format!("{written} images written next to {}", o.path.with_extension("").display()))
        }
        Format::Gif => {
            let file = std::io::BufWriter::new(std::fs::File::create(&o.path).map_err(err)?);
            let mut e = image::codecs::gif::GifEncoder::new_with_speed(file, o.gif_speed.clamp(1, 30));
            e.set_repeat(if o.gif_loop { image::codecs::gif::Repeat::Infinite } else { image::codecs::gif::Repeat::Finite(0) }).map_err(err)?;
            let d = image::Delay::from_numer_denom_ms(1000, o.fps.max(1.0).round() as u32);
            for f in &frames {
                if stopped() { return cancelled() }
                let pm = render_out(&scene, o, *f);
                let img = image::RgbaImage::from_raw(pm.width(), pm.height(), bytes(&pm, Some(AlphaMode::Straight))).ok_or("frame size")?;
                e.encode_frame(image::Frame::from_parts(img, 0, 0, d)).map_err(err)?;
                done.fetch_add(1, Ordering::Relaxed);
            }
            Ok(format!("wrote {}", o.path.display()))
        }
        Format::Mp4 | Format::Mov | Format::WebM => video(&scene, o, &frames, tag, done, cancel),
    }
}

/// ffmpeg writes JPEG files under temporary names, which then take their final ones.
fn jpeg_sequence(p: &Project, o: &ExportOptions, frames: &[usize], stem: &Path, done: &AtomicUsize, cancel: &AtomicBool) -> Res<usize> {
    use std::process::Stdio;
    let (w, h) = o.size(p);
    let dir = stem.parent().filter(|d| !d.as_os_str().is_empty()).map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let tmp = dir.join(format!(".t2rs-jpeg-{}-{}", std::process::id(), crate::model::new_uid()));
    std::fs::create_dir_all(&tmp).map_err(err)?;
    let q = 2 + (100 - o.jpeg_quality.clamp(1, 100)) * 29 / 99;
    let mut c = crate::media::tool("ffmpeg");
    c.args(["-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}"), "-i", "-"])
        .args(["-c:v", "mjpeg", "-q:v", &q.to_string(), "-pix_fmt", "yuvj444p", "-start_number", "0"])
        .arg(tmp.join("%06d.jpg")).stdin(Stdio::piped()).stdout(Stdio::null());
    let clean = |e: String| { let _ = std::fs::remove_dir_all(&tmp); e };
    let mut child = c.spawn().map_err(|e| clean(format!("ffmpeg could not start ({e})")))?;
    let mut pipe = child.stdin.take().ok_or("ffmpeg stdin")?;
    for f in frames {
        if cancel.load(Ordering::Relaxed) { let _ = child.kill(); let _ = child.wait(); return Err(clean("export cancelled".into())) }
        if pipe.write_all(&bytes(&render_out(p, o, *f), None)).is_err() { break }
        done.fetch_add(1, Ordering::Relaxed);
    }
    drop(pipe);
    let out = child.wait_with_output().map_err(|e| clean(e.to_string()))?;
    if !out.status.success() { return Err(clean(String::from_utf8_lossy(&out.stderr).trim().to_string())) }
    for (i, f) in frames.iter().enumerate() {
        let to = o.file(stem, *f, i);
        let _ = std::fs::remove_file(&to);
        std::fs::rename(tmp.join(format!("{i:06}.jpg")), &to).map_err(|e| clean(e.to_string()))?;
    }
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(frames.len())
}

fn video(p: &Project, o: &ExportOptions, frames: &[usize], tag: Option<crate::model::Profile>, done: &AtomicUsize, cancel: &AtomicBool) -> Res<String> {
    use std::process::Stdio;
    let (w, h) = o.size(p);
    let alpha = o.keeps_alpha();
    let mut wav: Option<PathBuf> = None;
    let mut c = crate::media::tool("ffmpeg");
    c.args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", if alpha { "rgba" } else { "rgb24" }])
        .args(["-s", &format!("{w}x{h}"), "-r", &o.fps.max(1.0).to_string(), "-i", "-"]);
    if o.sound(p) {
        let wv = o.path.with_extension("t2rs.wav");
        crate::media::write_wav(&wv, &crate::media::mix(p, frames[0], frames[frames.len() - 1], crate::media::pcm_now))?;
        c.arg("-i").arg(&wv);
        let kbps = format!("{}k", o.audio_kbps.clamp(32, 512));
        c.args(match o.format { Format::Mov => ["-c:a", "pcm_s16le", "-ar", "48000"], Format::WebM => ["-c:a", "libopus", "-b:a", "160k"], _ => ["-c:a", "aac", "-b:a", &kbps] });
        wav = Some(wv);
    }
    if let Some(t) = tag {
        let (primaries, transfer) = t.code();
        c.args(["-color_primaries", if primaries == 12 { "smpte432" } else { "bt709" }, "-color_trc", if transfer == 1 { "bt709" } else { "iec61966-2-1" }, "-colorspace", "bt709"]);
    }
    let crf = o.crf.min(51).to_string();
    match o.format {
        Format::Mov => {
            // ProRes 4444 keeps transparency; 422 HQ otherwise.
            c.args(["-vf", "scale=out_color_matrix=bt709", "-c:v", "prores_ks", "-profile:v", if alpha { "4" } else { "3" }, "-pix_fmt", if alpha { "yuva444p10le" } else { "yuv422p10le" }, "-vendor", "apl0"]);
        }
        Format::WebM => {
            c.args(["-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2,scale=out_color_matrix=bt709", "-c:v", "libvpx-vp9", "-crf", &crf, "-b:v", "0", "-row-mt", "1", "-pix_fmt", if alpha { "yuva420p" } else { "yuv420p" }]);
            if alpha { c.args(["-auto-alt-ref", "0"]); }
        }
        _ => {
            // 4:2:0 needs even dimensions.
            c.args(["-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2,scale=out_color_matrix=bt709", "-pix_fmt", o.chroma.pix_fmt(), "-preset", o.speed.x264()]);
            match o.rate {
                Rate::Crf => c.args(["-crf", &crf]),
                Rate::Bitrate => {
                    let m = o.mbps.clamp(0.1, 400.0);
                    c.args(["-b:v", &format!("{m}M"), "-maxrate", &format!("{}M", m * 1.5), "-bufsize", &format!("{}M", m * 2.0)])
                }
            };
            match o.codec {
                Codec::H264 => c.args(["-c:v", "libx264", "-movflags", "+faststart"]),
                // x265 prints its own log unless told not to.
                Codec::H265 => c.args(["-c:v", "libx265", "-tag:v", "hvc1", "-x265-params", "log-level=error"]),
            };
        }
    }
    c.arg(&o.path).stdin(Stdio::piped()).stdout(Stdio::null());
    let gone = |wav: &Option<PathBuf>| if let Some(w) = wav { let _ = std::fs::remove_file(w); };
    let mut child = match c.spawn() { Ok(c) => c, Err(e) => { gone(&wav); return Err(format!("ffmpeg could not start ({e}); {} export needs it", o.format.name())) } };
    let mut pipe = child.stdin.take().ok_or("ffmpeg stdin")?;
    for f in frames {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            gone(&wav);
            return Err("export cancelled".into());
        }
        let pm = render_out(p, o, *f);
        // On a broken pipe, ffmpeg's own message below explains why.
        if pipe.write_all(&bytes(&pm, alpha.then_some(AlphaMode::Straight))).is_err() { break }
        done.fetch_add(1, Ordering::Relaxed);
    }
    drop(pipe);
    let out = child.wait_with_output().map_err(err)?;
    gone(&wav);
    if !out.status.success() { return Err(format!("ffmpeg stopped ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim())) }
    Ok(format!("wrote {}", o.path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LevelKind, VStroke};
    fn sample() -> Project {
        let mut p = Project::new();
        p.width = 32;
        p.height = 32;
        p.ensure_drawing(0, 0, false).unwrap().edit_raster().unwrap().px.edit()[40..44].copy_from_slice(&[10, 20, 30, 40]);
        let c = p.add_column(LevelKind::Vector);
        p.ensure_drawing(c, 0, false).unwrap().edit_vector().unwrap()
            .strokes.push(VStroke::line(vec![[0.0, 0.0, 5.0], [9.0, 9.0, 5.0]], 2));
        p.columns[0].add_loop(0, 0);
        p.graph.set_blend(p.columns[0].obj, 3);
        p.graph.add_fx(p.columns[0].obj, crate::node_fx::Kind::Gaussian);
        p
    }
    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("t2rs-{n}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    #[test]
    fn save_load_renders_identically() {
        let (p, d) = (sample(), dir("save"));
        let f = d.join("a.t2rs");
        save(&p, &f).unwrap();
        save(&p, &f).unwrap();
        let q = load(&f).unwrap();
        assert!(q.columns == p.columns && q.graph == p.graph && q.objects == p.objects);
        assert_eq!(render_frame(&p, 2, 1.0, true).data(), render_frame(&q, 2, 1.0, true).data());
        let k = peek(&f).unwrap();
        let png = tiny_skia::Pixmap::decode_png(&k.png.unwrap()).unwrap();
        assert!((png.width(), png.height(), k.fps) == (32, 32, p.fps), "small scenes keep their size");
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Every kind of drawing, on a canvas mostly empty, with a held one, a blank one and a full one.
    fn mixed() -> Project {
        let mut p = Project::new();
        (p.width, p.height) = (320, 180);
        for (f, x) in [(0, 40), (1, 200)] {
            let r = p.ensure_drawing(0, f, true).unwrap().edit_raster().unwrap();
            for y in 60..90 { for x in x..x + 50 { r.px.edit()[(y * 320 + x) * 4..][..4].copy_from_slice(&[(x % 100) as u8, 20, y as u8, 200]) } }
        }
        p.ensure_drawing(0, 5, true);
        p.new_drawing(0, 6);
        let r = p.drawing_mut(0, 6).unwrap().edit_raster().unwrap();
        r.px.edit().chunks_exact_mut(4).enumerate().for_each(|(i, c)| c.copy_from_slice(&[(i % 251) as u8, (i / 320) as u8, 7, 255]));
        let t = p.add_column(LevelKind::Toonz);
        p.ensure_drawing(t, 0, false).unwrap().edit_toonz().unwrap().sweep([100.0, 50.0, 9.0], [220.0, 120.0, 20.0], 0.5, &|p, c| crate::raster_tools::Cm::ink_px(p, c, 1, false, false));
        let v = p.add_column(LevelKind::Vector);
        p.ensure_drawing(v, 0, false).unwrap().edit_vector().unwrap().strokes.push(VStroke::line(vec![[-50.0, 0.0, 5.0], [90.0, 9.0, 5.0]], 0));
        p.trim();
        p
    }
    fn same(p: &Project, q: &Project) {
        for ((_, a), (_, b)) in p.levels.iter().zip(&q.levels) {
            assert!(a.drawings.keys().eq(b.drawings.keys()));
            for (a, b) in a.drawings.values().zip(b.drawings.values()) {
                match (a, b) {
                    (Drawing::Raster(a), Drawing::Raster(b)) => assert!((a.w, a.h) == (b.w, b.h) && a.px == b.px),
                    (Drawing::Toonz(a), Drawing::Toonz(b)) => assert!((a.w, a.h) == (b.w, b.h) && a.px == b.px),
                    (Drawing::Vector(a), Drawing::Vector(b)) => assert!(a.strokes == b.strokes),
                    _ => panic!("another kind"),
                }
            }
        }
    }
    /// A scene saved in a browser brings its sounds along, and becomes a new one here.
    #[test]
    fn a_scene_from_a_browser_opens_with_its_sound() {
        let d = std::env::temp_dir().join(format!("aninim-packed-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut p = Project::new();
        p.name = "from the tablet".into();
        p.add_sound("voice", PathBuf::from("/web/1767052800123/voice.mp3"), 0, 1.0);
        let (text, mut files) = crate::store::write(&p).unwrap();
        for n in ["media/1767052800123/voice.mp3", "media/../../out.mp3", "media/12/../out.mp3"] { files.insert(n.into(), Arc::new(b"sound".to_vec())); }
        let f = d.join("a.anm.zip");
        std::fs::write(&f, zip_scene(&p, std::io::Cursor::new(vec![]), &text, &files, None).unwrap().into_inner()).unwrap();
        let mut st = crate::app::Studio::new();
        st.load(f.clone());
        assert_eq!(std::fs::read(&st.project.sounds[0].path).unwrap(), b"sound", "{:?}", st.status);
        assert!(st.project.name == "from the tablet" && !st.untouched(), "a new scene, still to be saved");
        for n in ["../x.mp3", "12/../x.mp3", "12/a/b.mp3", "/x.mp3", "1a/x.mp3", "12/c:x.mp3"] { assert_eq!(media_place(n), None, "{n}") }
        assert!(!pack(&p).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
    fn names(f: &Path) -> Vec<String> { zip::ZipArchive::new(std::fs::File::open(f).unwrap()).unwrap().file_names().filter(|n| n.starts_with(crate::store::DIR)).map(Into::into).collect() }
    use crate::model::Drawing;
    #[test]
    fn every_kind_of_drawing_comes_back_as_it_was() {
        let (mut p, d) = (mixed(), dir("kinds"));
        let f = d.join("a.anm");
        save(&p, &f).unwrap();
        assert_eq!(names(&f).len(), 5, "one file for each drawing that is not blank");
        let q = load(&f).unwrap();
        same(&p, &q);
        for f in 0..7 { assert_eq!(render_frame(&p, f, 1.0, true).data(), render_frame(&q, f, 1.0, true).data()) }
        // What was read is written back as it is, and what changes is not mixed up with it.
        let g = d.join("b.anm");
        let mut q = q;
        save(&q, &g).unwrap();
        same(&p, &load(&g).unwrap());
        for p in [&mut p, &mut q] {
            p.drawing_mut(0, 0).unwrap().edit_raster().unwrap().px[4 * 7 + 3] = 255;
            p.drawing_mut(1, 0).unwrap().edit_toonz().unwrap().px[9] = crate::raster_tools::pack(1, 0, 0);
            p.drawing_mut(2, 0).unwrap().edit_vector().unwrap().strokes[0].pts[0][0] = -70.0;
        }
        // Saved with the drawings still loose, then trimmed.
        save(&q, &g).unwrap();
        same(&p, &load(&g).unwrap());
        q.trim();
        save(&q, &g).unwrap();
        same(&p, &load(&g).unwrap());
        // In place, as text.
        same(&p, &serde_json::from_str(&serde_json::to_string(&q).unwrap()).unwrap());
        std::fs::remove_dir_all(d).unwrap();
    }
    /// The drawings of a scene as versions up to 0.2.8 wrote them: the whole canvas, in the text.
    fn as_before(p: &Project) -> serde_json::Value {
        use base64::Engine;
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let mut v = serde_json::to_value(p).unwrap();
        for (id, l) in &p.levels {
            for (n, d) in &l.drawings {
                v["levels"][id.to_string()]["drawings"][n.to_string()] = match d {
                    Drawing::Raster(r) => serde_json::json!({ "Raster": { "w": r.w, "h": r.h, "png": b64(&tiny_skia::PixmapRef::from_bytes(&r.px.full(), r.w, r.h).unwrap().encode_png().unwrap()) } }),
                    Drawing::Toonz(c) => {
                        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
                        for p in c.px.full().iter() { z.write_all(&p.to_le_bytes()).unwrap() }
                        serde_json::json!({ "Toonz": { "w": c.w, "h": c.h, "data": b64(&z.finish().unwrap()) } })
                    }
                    Drawing::Vector(v) => serde_json::json!({ "Vector": { "strokes": v.strokes } }),
                };
            }
        }
        v
    }
    #[test]
    fn scenes_from_before_open_and_get_lighter() {
        let (p, d) = (mixed(), dir("older"));
        let f = d.join("old.t2rs");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
        z.start_file("project.json", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(as_before(&p).to_string().as_bytes()).unwrap();
        z.finish().unwrap();
        let q = load(&f).unwrap();
        same(&p, &q);
        let held = |p: &Project| p.levels.values().flat_map(|l| l.drawings.values()).map(|d| d.bytes()).sum::<usize>();
        // Two small drawings, a line, a blank one and a full one, on canvases of 230 KB.
        assert!(held(&q) < 2 * 320 * 180 * 4, "{}", held(&q));
        save(&q, &f).unwrap();
        same(&p, &load(&f).unwrap());
        // A real file of an early version.
        let demo = load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("demo.t2rs")).unwrap();
        save(&demo, &f).unwrap();
        same(&demo, &load(&f).unwrap());
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Files from when each layer had a Blend node show the same picture.
    /// `ANINIM_OLD=a.anm;b.anm` adds others.
    #[test]
    fn older_files_look_the_same_with_merges() {
        let more = std::env::var("ANINIM_OLD").unwrap_or_default();
        let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("demo.t2rs");
        for f in std::iter::once(demo).chain(more.split(';').filter(|f| !f.is_empty()).map(PathBuf::from)) {
            let (a, b) = (open(&f).unwrap(), load(&f).unwrap());
            let blends = |p: &Project| p.graph.nodes.iter().filter(|n| n.kind == crate::node_fx::Kind::Blend).count();
            println!("{}: {} layers, {} nodes and now {}, {} blends and now {}", f.display(), a.columns.len(), a.graph.nodes.len(), b.graph.nodes.len(), blends(&a), blends(&b));
            for n in [0, a.len() / 2] {
                let r = |p: &Project| crate::render::render_frame(p, n, 480.0 / p.width as f32, true);
                let most = r(&a).data().iter().zip(r(&b).data()).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
                assert!(most <= 3, "{} frame {n}: {most} away", f.display());
            }
            for c in &a.columns { assert!(b.graph.blend_of(c.obj).is_some()) }
        }
    }
    #[test]
    fn a_failed_save_leaves_the_file_and_nothing_else() {
        let (p, d) = (mixed(), dir("fail"));
        let f = d.join("a.anm");
        save(&p, &f).unwrap();
        let before = std::fs::read(&f).unwrap();
        // The last step fails: the target cannot be replaced by a file.
        let wall = d.join("wall.anm");
        std::fs::create_dir_all(wall.join("full")).unwrap();
        assert!(save(&p, &wall).is_err());
        assert!(save(&p, &d.join("nowhere").join("a.anm")).is_err());
        // Cut short while writing: what was there is still whole.
        std::fs::write(d.join("a.anm.1-1.tmp"), &before[..before.len() / 2]).unwrap();
        same(&p, &load(&f).unwrap());
        assert_eq!(std::fs::read(&f).unwrap(), before);
        let mut left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["a.anm", "a.anm.1-1.tmp", "wall.anm"], "no temporary file is left by a failed save");
        // A file cut short or missing a drawing says so instead of opening half a scene.
        std::fs::write(&wall.join("full").join("half.anm"), &before[..before.len() / 2]).unwrap();
        assert!(load(&wall.join("full").join("half.anm")).is_err());
        let (text, mut files) = crate::store::write(&p).unwrap();
        files.pop_first();
        assert!(crate::store::read::<Project>(&text, files.into_iter().map(|(n, b)| (n, b.to_vec())).collect()).is_err_and(|e| e.contains("missing")));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn saves_at_the_same_time_do_not_mix() {
        let (p, d) = (mixed(), dir("both"));
        let f = d.join("a.anm");
        std::thread::scope(|s| for _ in 0..4 { s.spawn(|| for _ in 0..5 { save(&p.clone(), &f).unwrap() }); });
        same(&p, &load(&f).unwrap());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Memory, file size and times of a scene of 100 line drawings. Run by hand.
    #[test]
    #[ignore]
    fn weight() {
        let mut p = Project::new();
        for f in 0..100 {
            let r = p.ensure_drawing(0, f, true).unwrap().edit_raster().unwrap();
            let mut s = crate::brush_engine::Stroke::new(&Default::default(), [0, 0, 0, 255], r.w, r.h, &r.px.full());
            let (cx, cy) = (700.0 + f as f32 * 5.0, 540.0);
            for l in 0..6 { for i in 0..80 { let a = i as f32 * 0.08; s.add(r.px.edit(), cx + a.cos() * (60.0 + 45.0 * l as f32), cy + (a * (1.0 + l as f32 * 0.1)).sin() * (60.0 + 45.0 * l as f32), 0.7, 0.016); } }
            s.finish(r.px.edit(), cx, cy);
            p.trim();
        }
        let all = |p: &Project| p.levels.values().flat_map(|l| l.drawings.values()).map(|d| d.bytes()).sum::<usize>() as f32 / 1e6;
        let f = dir("weight").join("a.anm");
        let time = |n: &str, f: &mut dyn FnMut()| { let t = web_time::Instant::now(); f(); eprintln!("{n}: {:.0} ms", t.elapsed().as_secs_f32() * 1000.0) };
        eprintln!("memory: {:.0} MB (whole canvases: {:.0} MB)", all(&p), 100.0 * 1920.0 * 1080.0 * 4.0 / 1e6);
        time("first save", &mut || save(&p, &f).unwrap());
        p.drawing_mut(0, 0).unwrap().edit_raster().unwrap().px[3] = 255;
        p.trim();
        time("save after one change", &mut || save(&p, &f).unwrap());
        eprintln!("file: {:.1} MB, memory with the stored bytes: {:.0} MB", std::fs::metadata(&f).unwrap().len() as f32 / 1e6, all(&p));
        let mut q = None;
        time("open", &mut || q = Some(load(&f).unwrap()));
        same(&p, &q.unwrap());
    }
    #[test]
    fn exports_png_and_gif() {
        let d = dir("export");
        for (format, name) in [(Format::PngSequence, "s.png"), (Format::Gif, "s.gif")] {
            let p = sample();
            let j = export(p.clone(), ExportOptions { format, path: d.join(name), ..ExportOptions::new(&p) });
            while j.result.lock().unwrap().is_none() { std::thread::sleep(std::time::Duration::from_millis(5)) }
            assert!(j.result.lock().unwrap().as_ref().unwrap().is_ok());
        }
        assert!(d.join("s.0003.png").exists() && d.join("s.gif").exists());
        assert!(tiny_skia::Pixmap::load_png(d.join("s.0001.png")).is_ok(), "the tagged file is still a valid PNG");
        std::fs::remove_dir_all(d).unwrap();
    }
    fn wait(j: &Job) -> Res<String> {
        while j.result.lock().unwrap().is_none() { std::thread::sleep(std::time::Duration::from_millis(5)) }
        j.result.lock().unwrap().take().unwrap()
    }
    /// Two layers, the second hidden, on a transparent paper, three frames long.
    fn layered() -> Project {
        let mut p = Project::new();
        (p.width, p.height) = (40, 20);
        for f in 0..3 { p.ensure_drawing(0, f, true).unwrap().edit_raster().unwrap().px.edit()[..4].copy_from_slice(&[0, 0, 200, 200]); }
        let c = p.add_column(LevelKind::Raster);
        let r = p.ensure_drawing(c, 0, false).unwrap().edit_raster().unwrap();
        for y in 8..13 { for x in 18..23 { r.px.edit()[(y * 40 + x) * 4..(y * 40 + x + 1) * 4].copy_from_slice(&[255, 0, 0, 255]) } }
        p.columns[c].visible = false;
        p
    }
    /// Pixels of a TIFF written by `tiff_file`: width, height, samples per pixel, extra sample, data.
    fn read_tiff(f: &[u8]) -> (u32, u32, u32, u32, Vec<u8>) {
        assert_eq!(&f[..4], b"II*\0");
        let at = |i: usize| u32::from_le_bytes(f[i..i + 4].try_into().unwrap());
        let ifd = at(4) as usize;
        let n = u16::from_le_bytes([f[ifd], f[ifd + 1]]) as usize;
        let mut tag = std::collections::HashMap::new();
        for k in 0..n {
            let e = ifd + 2 + k * 12;
            let (t, ty, cnt) = (u16::from_le_bytes([f[e], f[e + 1]]), u16::from_le_bytes([f[e + 2], f[e + 3]]), at(e + 4));
            tag.insert(t, if ty == 3 && cnt == 1 { u16::from_le_bytes([f[e + 8], f[e + 9]]) as u32 } else { at(e + 8) });
        }
        let (off, len) = (tag[&273] as usize, tag[&279] as usize);
        let mut d = vec![];
        if tag[&259] == 8 { flate2::read::ZlibDecoder::new(&f[off..off + len]).read_to_end(&mut d).unwrap(); } else { d = f[off..off + len].to_vec() }
        (tag[&256], tag[&257], tag[&277], tag.get(&338).copied().unwrap_or(0), d)
    }
    #[test]
    fn sequences_follow_names_ranges_and_alpha() {
        let d = dir("seq");
        let mut p = layered();
        p.background = [255, 255, 255, 0];
        // PNG: names, a custom range and every second frame.
        let o = ExportOptions { path: d.join("a.png"), sep: "_".into(), digits: 3, frame_numbers: false, frames: Frames::Custom(0, 2), step: 2, transparent: true, ..ExportOptions::new(&p) };
        assert_eq!(o.frame_list(&p), vec![0, 2]);
        wait(&export(p.clone(), o.clone())).unwrap();
        assert!(d.join("a_001.png").exists() && d.join("a_002.png").exists() && !d.join("a_003.png").exists());
        let png = image::load_from_memory(&std::fs::read(d.join("a_001.png")).unwrap()).unwrap().to_rgba8();
        assert_eq!(png.get_pixel(0, 0).0, [0, 0, 255, 200], "straight alpha by default");
        assert_eq!(png.get_pixel(5, 5).0[3], 0, "transparent paper");
        // Stopping instead of replacing.
        let stop = ExportOptions { overwrite: false, ..o.clone() };
        assert!(stop.problem(&p).is_some_and(|e| e.contains("already exists")));
        // TIFF, premultiplied, with the hidden layer and twice the size.
        let t = ExportOptions { format: Format::TiffSequence, path: d.join("t.tif"), alpha: AlphaMode::Premultiplied, hidden: true, scale: 2.0, frames: Frames::Custom(0, 0), transparent: true, ..ExportOptions::new(&p) };
        wait(&export(p.clone(), t)).unwrap();
        let (w, h, spp, extra, px) = read_tiff(&std::fs::read(d.join("t.0001.tif")).unwrap());
        assert_eq!((w, h, spp, extra, px.len()), (80, 40, 4, 1, 80 * 40 * 4));
        assert_eq!(&px[..4], &[0, 0, 200, 200], "premultiplied, as rendered");
        assert!(px.chunks(4).any(|q| q[0] > 200 && q[3] > 200), "the hidden layer is rendered on request");
        // Opaque TIFF: RGB on the paper.
        let (_, _, spp, extra, px) = read_tiff(&tiff_file(&render_out(&p, &ExportOptions::new(&p), 0), None, false).unwrap());
        assert_eq!((spp, extra, px.len()), (3, 0, 40 * 20 * 3));
        // One sequence per layer, named after it.
        let l = ExportOptions { path: d.join("l.png"), per_layer: true, hidden: true, frames: Frames::Custom(0, 0), ..ExportOptions::new(&p) };
        let files = l.targets(&p);
        assert_eq!(files.len(), 2, "{files:?}");
        wait(&export(p.clone(), l)).unwrap();
        assert!(files.iter().all(|f| f.exists()));
        let red = |f: &PathBuf| image::open(f).unwrap().to_rgba8().pixels().any(|q| q.0[0] > 200 && q.0[1] < 50);
        assert!(!red(&files[0]) && red(&files[1]), "each layer alone");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn supersampling_keeps_the_size_and_smooths_edges() {
        let mut p = Project::new();
        (p.width, p.height) = (60, 60);
        let c = p.add_column(LevelKind::Vector);
        p.ensure_drawing(c, 0, false).unwrap().edit_vector().unwrap().strokes.push(VStroke::line(vec![[-25.0, -20.0, 3.0], [25.0, 22.0, 3.0]], 0));
        let levels = |n: u32| {
            let pm = render_out(&p, &ExportOptions { samples: n, ..ExportOptions::new(&p) }, 0);
            assert_eq!((pm.width(), pm.height()), (60, 60));
            pm.pixels().iter().map(|q| q.red()).collect::<std::collections::BTreeSet<_>>().len()
        };
        assert!(levels(4) > levels(1), "more shades along the edge: {} {}", levels(4), levels(1));
    }
    #[test]
    fn what_stops_an_export() {
        let p = layered();
        let o = ExportOptions::new(&p);
        assert!(o.problem(&p).is_some_and(|e| e.contains("where")), "no destination");
        let o = ExportOptions { path: std::env::temp_dir().join("no-such-folder-t2rs").join("x.png"), ..o };
        assert!(o.problem(&p).is_some_and(|e| e.contains("folder")));
        let o = ExportOptions { path: std::env::temp_dir().join("x.png"), frames: Frames::Custom(5, 2), ..o };
        assert!(o.frame_list(&p).is_empty() && o.problem(&p).is_some());
        // Sound only goes with untouched timing.
        let mut q = sample();
        q.add_sound("s", "x.wav".into(), 0, 1.0);
        let v = ExportOptions { format: Format::Mp4, ..ExportOptions::new(&q) };
        assert!(v.sound(&q) && !ExportOptions { step: 2, ..v.clone() }.sound(&q) && !ExportOptions { fps: 12.0, ..v.clone() }.sound(&q));
        assert!(!ExportOptions { format: Format::Gif, ..v }.sound(&q));
    }
    #[test]
    fn ffmpeg_formats() {
        if !have_ffmpeg() { return }
        let d = dir("ff");
        let mut p = layered();
        p.background = [255, 255, 255, 0];
        let j = ExportOptions { format: Format::JpegSequence, path: d.join("j.jpg"), jpeg_quality: 80, ..ExportOptions::new(&p) };
        wait(&export(p.clone(), j)).unwrap();
        assert!((1..=3).all(|i| d.join(format!("j.{i:04}.jpg")).exists()));
        assert!(std::fs::read_dir(&d).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with(".t2rs")), "temporary files are gone");
        for (format, name, alpha) in [(Format::Mp4, "h.mp4", false), (Format::Mov, "p.mov", true), (Format::WebM, "w.webm", true)] {
            // x265 is not happy with tiny pictures: a modest size.
            let o = ExportOptions { format, path: d.join(name), transparent: alpha, codec: Codec::H265, crf: 30, scale: 4.0, ..ExportOptions::new(&p) };
            wait(&export(p.clone(), o)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let i = crate::media::probe(&d.join(name)).unwrap();
            assert!(i.w == 160 && i.h == 80, "{name}");
        }
        // The advanced MP4 settings: a target bitrate, full-colour pixels, the fastest preset, on 2s.
        let o = ExportOptions { format: Format::Mp4, path: d.join("b.mp4"), rate: Rate::Bitrate, mbps: 2.0, chroma: Chroma::Yuv444, speed: Speed::Ultrafast, step: 2, scale: 4.0, ..ExportOptions::new(&p) };
        assert_eq!(o.frame_list(&p).len(), 2, "every other frame of three");
        wait(&export(p.clone(), o)).unwrap_or_else(|e| panic!("b.mp4: {e}"));
        assert!(crate::media::probe(&d.join("b.mp4")).is_ok());
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Needs ffmpeg in PATH.
    #[test]
    #[ignore]
    fn exports_mp4() {
        let d = dir("mp4");
        let mut p = sample();
        let w = d.join("in.wav");
        crate::media::write_wav(&w, &vec![4000; crate::media::RATE]).unwrap();
        p.add_sound("s", w, 0, 0.5);
        p.width = 33; // odd on purpose
        let o = ExportOptions { format: Format::Mp4, path: d.join("s.mp4"), ..ExportOptions::new(&p) };
        let j = export(p, o);
        while j.result.lock().unwrap().is_none() { std::thread::sleep(std::time::Duration::from_millis(5)) }
        j.result.lock().unwrap().take().unwrap().unwrap();
        let i = crate::media::probe(&d.join("s.mp4")).unwrap();
        assert!(i.audio && i.w == 34 && !d.join("s.t2rs.wav").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
