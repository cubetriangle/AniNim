//! Importers for Photoshop `.abr` and Procreate `.brush` / `.brushset`.
use crate::brush_engine::{Blend, Brush, Glaze, GrainBlend, Tip};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::Arc;

type Res<T> = Result<T, String>;
const MAX_SIDE: u32 = 8192;
const MAX_ENTRY: u64 = 256 << 20;

/// Brushes read from a file, and what the user should know about them.
#[derive(Default)]
pub struct Imported { pub brushes: Vec<Brush>, pub notes: Vec<String> }

pub fn import(path: &Path) -> Res<Imported> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Imported").to_string();
    // Procreate brushes copied out of iCloud are folders.
    if path.is_dir() { return folder(path, &stem) }
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    if data.is_empty() { return Err("the file is empty. If it lives in iCloud, download it first.".into()) }
    let out = match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
        "abr" => Imported { brushes: parse_abr(&data, &stem)?, notes: vec![] },
        "brush" | "brushset" => parse_procreate(&data, &stem)?,
        e => return Err(format!("unsupported brush file .{e}")),
    };
    if out.brushes.is_empty() { Err("no usable brush found in this file".into()) } else { Ok(out) }
}

// ---------------------------------------------------------------- Photoshop

struct Rd<'a> { d: &'a [u8], p: usize }
impl<'a> Rd<'a> {
    fn new(d: &'a [u8]) -> Self { Rd { d, p: 0 } }
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.p.checked_add(n).filter(|e| *e <= self.d.len()).ok_or("truncated file")?;
        let s = &self.d[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn left(&self) -> usize { self.d.len() - self.p }
    fn u8(&mut self) -> Res<u8> { Ok(self.take(1)?[0]) }
    fn u16(&mut self) -> Res<u16> { Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap())) }
    fn u32(&mut self) -> Res<u32> { Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap())) }
    fn f64(&mut self) -> Res<f64> { Ok(f64::from_be_bytes(self.take(8)?.try_into().unwrap())) }
    fn unicode(&mut self) -> Res<String> {
        let n = self.u32()? as usize;
        let b = self.take(n.checked_mul(2).ok_or("bad string")?)?;
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        Ok(String::from_utf16_lossy(&u).trim_end_matches('\0').to_string())
    }
    /// Descriptor key: length 0 means a four-character code.
    fn key(&mut self) -> Res<String> {
        let n = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(if n == 0 { 4 } else { n })?).into_owned())
    }
}

/// Bounds, depth, compression and pixels: shared by every ABR version.
fn abr_image(r: &mut Rd) -> Res<(u32, u32, Vec<u8>)> {
    let (t, l, b, rt) = (r.u32()? as i32, r.u32()? as i32, r.u32()? as i32, r.u32()? as i32);
    let (w, h) = (rt.wrapping_sub(l), b.wrapping_sub(t));
    if w <= 0 || h <= 0 || w as u32 > MAX_SIDE || h as u32 > MAX_SIDE { return Err("bad brush size".into()) }
    let (w, h) = (w as usize, h as usize);
    let depth = r.u16()?;
    let bytes = match depth { 8 => 1, 16 => 2, d => return Err(format!("unsupported depth {d}")) };
    let row = w * bytes;
    let mut raw = Vec::with_capacity(row * h);
    match r.u8()? {
        0 => raw.extend_from_slice(r.take(row * h)?),
        1 => {
            let lens = (0..h).map(|_| r.u16()).collect::<Res<Vec<_>>>()?;
            for n in lens {
                let start = raw.len();
                unpack_bits(r.take(n as usize)?, &mut raw);
                raw.resize(start + row, 0);
            }
        }
        c => return Err(format!("unsupported compression {c}")),
    }
    let px = if bytes == 2 { raw.chunks_exact(2).map(|c| c[0]).collect() } else { raw };
    Ok((w as u32, h as u32, px))
}

fn unpack_bits(src: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < src.len() {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let end = (i + n as usize + 1).min(src.len());
            out.extend_from_slice(&src[i..end]);
            i = end;
        } else if n != -128 && i < src.len() {
            out.extend(std::iter::repeat(src[i]).take((1 - n as isize) as usize));
            i += 1;
        }
    }
}

fn parse_abr(data: &[u8], stem: &str) -> Res<Vec<Brush>> {
    let mut r = Rd::new(data);
    match r.u16()? {
        v @ (1 | 2) => abr_v12(&mut r, v, stem),
        6 | 7 | 9 | 10 => {
            let sub = r.u16()?;
            abr_v6(&mut r, sub, stem)
        }
        v => Err(format!("unsupported ABR version {v}")),
    }
}

fn abr_v12(r: &mut Rd, ver: u16, stem: &str) -> Res<Vec<Brush>> {
    let n = r.u16()?;
    let mut out = vec![];
    for i in 0..n {
        let kind = r.u16()?;
        let len = r.u32()? as usize;
        let mut b = Rd::new(r.take(len)?);
        let parsed: Res<Brush> = (|| {
            b.u32()?;
            let spacing = b.u16()? as f32 / 100.0;
            let mut br = imported(format!("{stem} {}", i + 1), stem);
            br.spacing = spacing.clamp(0.02, 5.0);
            match kind {
                1 => {
                    br.size = b.u16()? as f32;
                    br.roundness = (b.u16()? as f32 / 100.0).clamp(0.05, 1.0);
                    br.angle = -(b.u16()? as i16 as f32);
                    br.hardness = b.u16()? as f32 / 100.0;
                }
                2 => {
                    if ver == 2 {
                        let name = b.unicode()?;
                        if !name.is_empty() { br.name = name }
                    }
                    b.u8()?;
                    b.take(8)?;
                    let (w, h, px) = abr_image(&mut b)?;
                    br.size = w.max(h) as f32;
                    br.tip = Tip::new(w, h, px).map(Arc::new);
                }
                k => return Err(format!("unknown brush type {k}")),
            }
            Ok(br)
        })();
        // One damaged brush must not lose the rest of the set.
        if let Ok(b) = parsed { out.push(b) }
    }
    Ok(out)
}

#[derive(Debug)]
enum Val { Obj(HashMap<String, Val>), List(Vec<Val>), Num(f64), Text(String), Bool(bool), Other }
impl Val {
    fn get(&self, k: &str) -> Option<&Val> { match self { Val::Obj(m) => m.get(k), _ => None } }
    fn num(&self, k: &str) -> Option<f32> { match self.get(k)? { Val::Num(n) => Some(*n as f32), _ => None } }
    fn text(&self, k: &str) -> Option<&str> { match self.get(k)? { Val::Text(s) => Some(s), _ => None } }
    fn flag(&self, k: &str) -> bool { matches!(self.get(k), Some(Val::Bool(true))) }
}

fn descriptor(r: &mut Rd, depth: u32) -> Res<Val> {
    if depth > 32 { return Err("descriptor too deep".into()) }
    r.unicode()?;
    r.key()?;
    let n = r.u32()?;
    let mut m = HashMap::new();
    for _ in 0..n {
        let k = r.key()?;
        let t = r.take(4)?;
        m.insert(k, value(r, t, depth)?);
    }
    Ok(Val::Obj(m))
}
fn value(r: &mut Rd, t: &[u8], depth: u32) -> Res<Val> {
    if depth > 32 { return Err("descriptor too deep".into()) }
    Ok(match t {
        b"Objc" | b"GlbO" => descriptor(r, depth + 1)?,
        b"VlLs" => {
            let n = r.u32()?;
            let mut v = vec![];
            for _ in 0..n {
                let t = r.take(4)?;
                v.push(value(r, t, depth + 1)?);
            }
            Val::List(v)
        }
        b"doub" => Val::Num(r.f64()?),
        b"UntF" => { r.take(4)?; Val::Num(r.f64()?) }
        b"TEXT" => Val::Text(r.unicode()?),
        b"enum" => { r.key()?; Val::Text(r.key()?) }
        b"long" => Val::Num(r.u32()? as i32 as f64),
        b"comp" => { r.take(8)?; Val::Other }
        b"bool" => Val::Bool(r.u8()? != 0),
        b"type" | b"GlbC" => { r.unicode()?; r.key()?; Val::Other }
        b"alis" | b"tdta" | b"Pth " => { let n = r.u32()? as usize; r.take(n)?; Val::Other }
        b"UnFl" => { r.take(4)?; let n = r.u32()? as usize; r.take(n.saturating_mul(8))?; Val::Other }
        t => return Err(format!("unknown descriptor type {}", String::from_utf8_lossy(t))),
    })
}

fn abr_v6(r: &mut Rd, sub: u16, stem: &str) -> Res<Vec<Brush>> {
    let mut samples: Vec<(String, Arc<Tip>)> = vec![];
    let mut desc = None;
    while r.left() >= 12 {
        if r.take(4)? != b"8BIM" { break }
        let key = r.take(4)?;
        let len = r.u32()? as usize;
        let body = r.take(len.min(r.left()))?;
        match key {
            b"samp" => {
                let mut s = Rd::new(body);
                while s.left() > 4 {
                    let n = s.u32()? as usize;
                    let Ok(e) = s.take(n) else { break };
                    s.p = (s.p + (4 - n % 4) % 4).min(body.len());
                    let img: Res<_> = (|| {
                        let mut e = Rd::new(e);
                        let id = e.u8()? as usize;
                        let id = String::from_utf8_lossy(e.take(id)?).into_owned();
                        e.take(if sub == 1 { 10 } else { 264 })?;
                        let (w, h, px) = abr_image(&mut e)?;
                        Ok((id, Arc::new(Tip::new(w, h, px).ok_or("bad tip")?)))
                    })();
                    if let Ok(i) = img { samples.push(i) }
                }
            }
            b"desc" => {
                let mut d = Rd::new(body);
                if d.u32().is_ok() { desc = descriptor(&mut d, 0).ok() }
            }
            _ => {}
        }
        r.p = (r.p + (4 - len % 4) % 4).min(r.d.len());
    }
    let mut out = vec![];
    if let Some(Val::List(l)) = desc.as_ref().and_then(|d| d.get("Brsh")) {
        for p in l { if let Some(b) = abr_preset(p, &samples, stem, out.len()) { out.push(b) } }
    }
    if out.is_empty() {
        for (i, (_, t)) in samples.iter().enumerate() {
            let mut b = imported(format!("{stem} {}", i + 1), stem);
            b.size = t.mips[0].0.max(t.mips[0].1) as f32;
            b.tip = Some(t.clone());
            b.spacing = 0.25;
            out.push(b);
        }
    }
    Ok(out)
}

fn abr_preset(p: &Val, samples: &[(String, Arc<Tip>)], stem: &str, i: usize) -> Option<Brush> {
    let tip = p.get("Brsh")?;
    let mut b = imported(p.text("Nm  ").map_or_else(|| format!("{stem} {}", i + 1), |s| s.to_string()), stem);
    b.size = tip.num("Dmtr").unwrap_or(30.0).clamp(1.0, 2000.0);
    b.hardness = tip.num("Hrdn").map_or(1.0, |v| v / 100.0);
    b.angle = -tip.num("Angl").unwrap_or(0.0);
    b.roundness = tip.num("Rndn").map_or(1.0, |v| v / 100.0).clamp(0.05, 1.0);
    b.spacing = tip.num("Spcn").map_or(0.25, |v| v / 100.0).clamp(0.01, 10.0);
    if let Some(id) = tip.text("sampledData") {
        b.tip = Some(samples.iter().find(|s| s.0 == id)?.1.clone());
    }
    // Control 2 = pen pressure.
    let dynamics = |k: &str| p.get(k).map(|d| (d.num("bVTy").unwrap_or(0.0) as i32 == 2, d.num("jitter").unwrap_or(0.0) / 100.0));
    if p.flag("useTipDynamics") {
        if let Some((pen, j)) = dynamics("szVr") {
            b.size_jitter = j;
            if pen { b.p_size = 1.0 - p.num("minimumDiameter").unwrap_or(0.0) / 100.0 }
        }
        if let Some(d) = p.get("angleDynamics") {
            b.rot_jitter = d.num("jitter").unwrap_or(0.0) / 100.0;
            // 6 / 7 = initial direction / direction
            b.follow = matches!(d.num("bVTy").unwrap_or(0.0) as i32, 6 | 7);
        }
    }
    if p.flag("useScatter") {
        b.scatter = p.get("scatterDynamics").and_then(|d| d.num("jitter")).unwrap_or(0.0) / 100.0;
        b.count = (p.num("Cnt ").unwrap_or(1.0) as u32).clamp(1, 16);
    }
    if p.flag("usePaintDynamics") {
        if let Some((pen, j)) = dynamics("opVr") {
            b.opacity_jitter = j;
            if pen { b.p_opacity = 1.0 }
        }
        if let Some((true, _)) = dynamics("prVr") { b.p_flow = 1.0 }
    }
    if p.flag("useTexture") {
        b.grain_depth = p.num("textureDepth").unwrap_or(50.0) / 100.0 * 0.7;
        b.grain_scale = p.num("textureScale").map_or(1.0, |v| v / 100.0).clamp(0.1, 10.0);
        // The pattern bitmap lives in the 'patt' block; a paper grain stands in for it.
        b.grain = Some(crate::brush_library::paper());
    }
    if p.flag("Wtdg") { b.wet_edges = 0.8 }
    Some(b)
}

fn imported(name: String, category: &str) -> Brush {
    Brush { name, category: format!("Imported: {category}"), imported: true, smoothing: 0.0, hardness: 1.0, ..Default::default() }
}

// ---------------------------------------------------------------- Procreate

/// Files of a set, by path with forward slashes.
type Files<'a> = dyn FnMut(&str) -> Res<Vec<u8>> + 'a;

fn parse_procreate(data: &[u8], stem: &str) -> Res<Imported> { procreate_zip(data, stem, 0) }
fn procreate_zip(data: &[u8], stem: &str, depth: u32) -> Res<Imported> {
    let mut z = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| match data {
        [b'P', b'K', 3, 4, ..] => format!("the file is damaged or was not fully downloaded ({e})"),
        [b'R', b'a', b'r', ..] => "this is a RAR archive: extract it, then import the .brush files inside".into(),
        [b'<', ..] => "this is a web page, not a brush: the download went wrong".into(),
        _ => "this is not a Procreate brush file".into(),
    })?;
    // Some tools write backslashes. Names are looked up as stored, and reasoned about normalised.
    let names: Vec<(String, String)> = z.file_names().map(|n| (n.replace('\\', "/"), n.to_string())).collect();
    let clean: Vec<String> = names.iter().map(|n| n.0.clone()).collect();
    let mut out = procreate(&clean, &mut |n| {
        let real = names.iter().find(|x| x.0 == n).map(|x| x.1.as_str()).ok_or("missing")?;
        let f = z.by_name(real).map_err(|e| e.to_string())?;
        let mut v = vec![];
        f.take(MAX_ENTRY).read_to_end(&mut v).map_err(|e| e.to_string())?;
        Ok(v)
    }, stem);
    // Packs sometimes hold whole .brush or .brushset files.
    for (n, real) in names.iter().filter(|n| depth == 0 && !junk(&n.0) && [".brush", ".brushset"].iter().any(|e| n.0.to_lowercase().ends_with(e))) {
        let name = n.rsplit('/').next().unwrap_or(n);
        let mut v = vec![];
        let read = z.by_name(real).map_err(|e| e.to_string()).and_then(|f| f.take(MAX_ENTRY).read_to_end(&mut v).map_err(|e| e.to_string()));
        match read.and_then(|_| procreate_zip(&v, name.rsplit_once('.').map_or(name, |x| x.0), 1)) {
            Ok(o) => { out.brushes.extend(o.brushes); out.notes.extend(o.notes) }
            Err(e) => out.notes.push(format!("{name}: {e}")),
        }
    }
    if out.brushes.is_empty() {
        return Err(if out.notes.is_empty() { "this archive holds no Procreate brush".into() } else { out.notes.join(" ") });
    }
    Ok(out)
}
/// A brush or a set stored as a folder.
fn folder(path: &Path, stem: &str) -> Res<Imported> {
    fn walk(d: &Path, base: &Path, depth: u32, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { if depth < 4 { walk(&p, base, depth + 1, out) } }
            else if let Ok(r) = p.strip_prefix(base) { out.push(r.to_string_lossy().replace('\\', "/")) }
        }
    }
    let mut names = vec![];
    walk(path, path, 0, &mut names);
    if names.is_empty() { return Err("this brush is only a placeholder, its contents are still in iCloud. Choose \"Always keep on this device\" in Explorer, then import it again.".into()) }
    let out = procreate(&names, &mut |n| {
        let p = path.join(n);
        if std::fs::metadata(&p).map_err(|e| e.to_string())?.len() > MAX_ENTRY { return Err("too large".into()) }
        std::fs::read(p).map_err(|e| e.to_string())
    }, stem);
    if out.brushes.is_empty() { Err("this folder holds no Procreate brush".into()) } else { Ok(out) }
}
/// Parts of an archive that are not brushes of their own: the second half of dual brushes, the
/// copy used to reset a brush, previews and macOS leftovers.
fn junk(n: &str) -> bool {
    n.split('/').any(|p| {
        let l = p.to_lowercase();
        l.strip_prefix("sub").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) || l == "reset" || l == "__macosx" || l == "quicklook" || l.starts_with("._")
    })
}

fn procreate(names: &[String], read: &mut Files, stem: &str) -> Imported {
    let mut dirs: Vec<String> = vec![];
    for n in names.iter().filter(|n| !junk(n)) {
        let (dir, file) = n.rsplit_once('/').unwrap_or(("", n));
        if ["brush.archive", "shape.png", "grain.png"].contains(&file.to_lowercase().as_str()) && !dirs.iter().any(|d| d == dir) { dirs.push(dir.into()) }
    }
    dirs.sort();
    let mut set = stem.to_string();
    // brushset.plist stores the name of the set and the display order
    let info = names.iter().find(|n| n.to_lowercase().ends_with("brushset.plist") && !junk(n)).and_then(|n| read(n).ok());
    if let Some(d) = info.and_then(|d| plist::Value::from_reader(Cursor::new(d)).ok()).as_ref().and_then(|v| v.as_dictionary()) {
        if let Some(n) = d.get("name").and_then(|n| n.as_string()).filter(|n| !n.trim().is_empty()) { set = n.into() }
        if let Some(l) = d.get("brushes").and_then(|b| b.as_array()) {
            dirs.sort_by_key(|d| { let last = d.rsplit('/').next().unwrap_or(d); l.iter().position(|v| v.as_string() == Some(last)).unwrap_or(usize::MAX) });
        }
    }
    let mut out = Imported::default();
    let mut stand_ins = 0;
    for d in dirs {
        let file = |name: &str| names.iter().find(|n| { let (p, f) = n.rsplit_once('/').unwrap_or(("", n)); p == d && f.eq_ignore_ascii_case(name) }).cloned();
        let root = file("Brush.archive").map(|n| read(&n).and_then(|b| plist::Value::from_reader(Cursor::new(b)).map_err(|e| e.to_string())));
        let arch = match &root { Some(Ok(v)) => Archive::new(v), _ => None };
        let label = arch.as_ref().and_then(|a| a.text("name")).unwrap_or_else(|| {
            let last = d.rsplit('/').next().unwrap_or(&d);
            // Folders are usually named after an identifier, which tells nothing.
            if last.is_empty() || last.len() > 30 { format!("{set} {}", out.brushes.len() + 1) } else { last.to_string() }
        });
        // Settings that cannot be read are no reason to lose the brush: its images are enough.
        let empty = plist::Dictionary::new();
        let a = arch.unwrap_or(Archive { objects: &[], root: &empty });
        let mut picture = |name: &str, key: &str, invert: bool, shape: bool| -> Option<Res<Arc<Tip>>> {
            let base = a.text(key).map(|p| p.rsplit('/').next().unwrap_or(&p).to_string());
            // Normally Shape.png and Grain.png; some tools store the image under its own name.
            let n = file(name).or_else(|| base.and_then(|b| names.iter().find(|n| n.rsplit('/').next().is_some_and(|f| f.eq_ignore_ascii_case(&b))).cloned()))?;
            Some(read(&n).and_then(|p| tip(&p, invert, shape)))
        };
        let shape = picture("Shape.png", "bundledShapePath", a.flag("shapeInverted"), true);
        let grain = picture("Grain.png", "bundledGrainPath", a.flag("textureInverted"), false);
        if matches!(root, None | Some(Err(_))) && !matches!(shape, Some(Ok(_))) && !matches!(grain, Some(Ok(_))) {
            out.notes.push(format!("{label}: the brush is damaged, neither its settings nor its images can be read."));
            continue;
        }
        if matches!(root, Some(Err(_))) { out.notes.push(format!("{label}: damaged settings, defaults are used.")) }
        for (p, what) in [(&shape, "shape"), (&grain, "grain")] { if let Some(Err(e)) = p { out.notes.push(format!("{label}: {what} image not readable ({e}).")) } }
        let found = |p: Option<Res<Arc<Tip>>>| p.and_then(|r| r.ok());
        let (mut shape, mut grain) = (found(shape), found(grain));
        // Textures shipped with Procreate are only named in the file: something close takes their place.
        let mut stood = false;
        if shape.is_none() { if let Some(n) = a.text("bundledShapePath") { shape = crate::brush_library::stand_in_shape(&n); stood = true } }
        if grain.is_none() { if let Some(n) = a.text("bundledGrainPath") { grain = crate::brush_library::stand_in_grain(&n); stood = true } }
        stand_ins += stood as usize;
        out.brushes.push(a.brush(label, shape, grain, &set));
    }
    if stand_ins > 0 { out.notes.push(format!("{stand_ins} brush(es) use textures built into Procreate, which are not part of the file. Similar ones replace them.")) }
    out
}

/// Grey levels of a stamp or a grain, whatever the image stores them in.
pub fn tip(data: &[u8], invert: bool, shape: bool) -> Res<Arc<Tip>> {
    let mut im = match image::load_from_memory(data) {
        Ok(i) => i.to_luma_alpha8(),
        // JPEG and others: through the same reader as imported pictures.
        Err(e) => {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let f = std::env::temp_dir().join(format!("t2rs-tip-{}-{}.img", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            std::fs::write(&f, data).map_err(|e| e.to_string())?;
            let pm = crate::media::image(&f);
            let _ = std::fs::remove_file(&f);
            let pm = pm.map_err(|_| e.to_string())?;
            let px = pm.data().chunks_exact(4).flat_map(|p| [((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8, 255]).collect();
            image::GrayAlphaImage::from_raw(pm.width(), pm.height(), px).ok_or("image size")?
        }
    };
    if im.width() > 1024 || im.height() > 1024 {
        let k = 1024.0 / im.width().max(im.height()) as f32;
        let (w, h) = ((im.width() as f32 * k).max(1.0) as u32, (im.height() as f32 * k).max(1.0) as u32);
        im = image::imageops::resize(&im, w, h, image::imageops::FilterType::Triangle);
    }
    // White paints. When the drawing is only in the transparency, the transparency is the mask.
    let range = |k: usize| im.pixels().fold((255, 0), |r: (u8, u8), p| (r.0.min(p.0[k]), r.1.max(p.0[k])));
    let (luma, alpha) = (range(0), range(1));
    let by_alpha = alpha.1 - alpha.0 > 8 && luma.1 - luma.0 <= 8;
    let mut d: Vec<u8> = im.pixels().map(|p| {
        let v = if by_alpha { p.0[1] } else { (p.0[0] as u32 * p.0[1] as u32 / 255) as u8 };
        if invert { 255 - v } else { v }
    }).collect();
    // A stamp lies on an empty ground: a light border means the image is a dark mark on paper,
    // which would otherwise paint a full square.
    let (iw, ih) = (im.width() as usize, im.height() as usize);
    let border: Vec<u8> = (0..iw).flat_map(|x| [d[x], d[(ih - 1) * iw + x]]).chain((0..ih).flat_map(|y| [d[y * iw], d[y * iw + iw - 1]])).collect();
    let edge = border.iter().map(|v| *v as u32).sum::<u32>() / border.len().max(1) as u32;
    if shape && edge > 160 {
        // Turned over, the paper becomes the empty ground: whatever grey it had goes with it.
        let ground = 255 - edge.min(255) as u8;
        for v in &mut d { *v = (255 - *v).saturating_sub(ground) }
    }
    let top = d.iter().copied().max().unwrap_or(0);
    if top < 8 && shape {
        // A stamp that paints nothing was stored the other way round.
        for v in &mut d { *v = 255 - *v }
    } else if (8..255).contains(&top) && shape {
        // The densest point of a stamp paints at full strength.
        for v in &mut d { *v = (*v as u32 * 255 / top as u32) as u8 }
    }
    Tip::new(im.width(), im.height(), d).map(Arc::new).ok_or("empty image".into())
}

/// Other names a setting is stored under, by the name the importer asks for.
const ALIASES: &[(&str, &[&str])] = &[
    ("grainDepth", &["textureDepth"]),
    ("grainBlendMode", &["grainBlendModeExtended"]),
];

/// Read-only view of an NSKeyedArchiver plist's root object.
struct Archive<'a> { objects: &'a [plist::Value], root: &'a plist::Dictionary }
impl<'a> Archive<'a> {
    fn new(v: &'a plist::Value) -> Option<Self> {
        let d = v.as_dictionary()?;
        // Plain property lists, without the archiver around them, hold the settings directly.
        let Some(objects) = d.get("$objects").and_then(|o| o.as_array()) else { return Some(Archive { objects: &[], root: d }) };
        let top = d.get("$top").and_then(|t| t.as_dictionary()).and_then(|t| t.get("root").or_else(|| t.values().next())?.as_uid());
        let named = top.and_then(|u| objects.get(u.get() as usize)?.as_dictionary());
        // Otherwise the settings are the largest dictionary.
        let root = named.or_else(|| objects.iter().filter_map(|o| o.as_dictionary()).max_by_key(|d| d.len()))?;
        Some(Archive { objects, root })
    }
    fn follow(&self, v: &'a plist::Value) -> Option<&'a plist::Value> { match v.as_uid() { Some(u) => self.objects.get(u.get() as usize), None => Some(v) } }
    fn get(&self, k: &str) -> Option<&'a plist::Value> { self.follow(self.root.get(k)?) }
    fn text(&self, k: &str) -> Option<String> { self.get(k)?.as_string().filter(|s| *s != "$null" && !s.trim().is_empty()).map(String::from) }
    fn num(&self, k: &str) -> Option<f32> {
        let v = self.get(k)?;
        let n = v.as_real().or_else(|| v.as_signed_integer().map(|i| i as f64))
            .or_else(|| v.as_boolean().map(|b| b as u8 as f64))
            .or_else(|| v.as_string().and_then(|s| s.trim().parse().ok()))?;
        Some(n as f32).filter(|n| n.is_finite())
    }
    fn flag(&self, k: &str) -> bool { self.num(k).unwrap_or(0.0) != 0.0 }
    /// A response curve, stored as points like "{0.25, 0.4}".
    fn curve(&self, k: &str) -> Option<crate::brush_engine::Response> {
        let points = self.follow(self.get(k)?.as_dictionary()?.get("points")?)?;
        let list = points.as_array().or_else(|| self.follow(points.as_dictionary()?.get("NS.objects")?)?.as_array())?;
        let mut v: Vec<(f32, f32)> = list.iter().filter_map(|p| {
            let t = self.follow(p)?.as_string()?.trim_matches(['{', '}', ' ']);
            let (x, y) = t.split_once(',')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        }).filter(|p: &(f32, f32)| p.0.is_finite() && p.1.is_finite()).collect();
        if v.len() < 2 { return None }
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        Some(std::array::from_fn(|i| {
            let x = i as f32 / 4.0;
            let k = v.partition_point(|p| p.0 <= x).clamp(1, v.len() - 1);
            let (a, b) = (v[k - 1], v[k]);
            let t = ((x - a.0) / (b.0 - a.0).max(1e-4)).clamp(0.0, 1.0);
            (a.1 + (b.1 - a.1) * t).clamp(0.0, 1.0)
        }))
    }

    fn brush(&self, name: String, shape: Option<Arc<Tip>>, grain: Option<Arc<Tip>>, set: &str) -> Brush {
        // Versions of Procreate name a few settings differently: the first name found wins.
        let n = |k: &str, d: f32| self.num(k).or_else(|| ALIASES.iter().find(|a| a.0 == k).and_then(|a| a.1.iter().find_map(|k| self.num(k)))).unwrap_or(d);
        let unit = |k: &str, d: f32| n(k, d).clamp(0.0, 1.0);
        let mut b = imported(name, set);
        b.tip = shape;
        // The size slider goes up to maxSize, whose unit is about a hundred pixels.
        let max = n("maxSize", 1.0).clamp(0.01, 16.0);
        b.size = (unit("paintSize", 0.3) * max * 100.0).clamp(2.0, 600.0);
        b.spacing = n("plotSpacing", 0.1).clamp(0.02, 4.0);
        b.scatter = n("plotJitter", 0.0).clamp(0.0, 4.0);
        // shapeScatter turns each stamp at random; shapeRotation 1 follows the stroke, -1 goes against it.
        b.rot_jitter = unit("shapeScatter", 0.0);
        let turn = n("shapeRotation", 0.0);
        b.follow = turn.abs() > 0.5;
        b.angle = n("shapeAngle", 0.0).to_degrees() + if turn < -0.5 { 180.0 } else { 0.0 };
        // Zero stands for a single stamp.
        b.count = (n("shapeCount", 1.0) as u32).clamp(1, 16);
        b.roundness = n("shapeRoundness", 1.0).abs().clamp(0.05, 1.0);
        b.opacity = n("paintOpacity", 1.0).clamp(0.05, 1.0) * n("maxOpacity", 1.0).clamp(0.05, 1.0);
        b.p_size = unit("dynamicsPressureSize", 0.0);
        b.p_opacity = unit("dynamicsPressureOpacity", 0.0);
        b.p_flow = unit("dynamicsPressureBleed", 0.0);
        let key = if b.p_size > 0.0 { "dynamicsPressureSizeCurve" } else { "dynamicsPressureOpacityCurve" };
        if let Some(c) = self.curve(key) { b.pressure_curve = c }
        b.v_size = unit("dynamicsSpeedSize", 0.0);
        b.v_opacity = unit("dynamicsSpeedOpacity", 0.0);
        b.size_jitter = unit("dynamicsJitterSize", 0.0);
        b.opacity_jitter = unit("dynamicsJitterOpacity", 0.0);
        b.flow = n("dynamicsGlazedFlow", 1.0).clamp(0.05, 1.0);
        // Procreate's StreamLine and stabilisation trail behind the pen and snap to the release
        // point: imported brushes start without them, and can turn on the smoothing here.
        b.smoothing = 0.0;
        b.wet = unit("dynamicsMix", 0.0);
        // Never so diluted that an empty canvas stays empty.
        b.dilution = unit("dynamicsWetAccumulation", 0.0).min(0.6);
        b.wet_edges = unit("wetEdgesAmount", 0.0);
        if let Some(g) = &grain {
            b.grain_depth = unit("grainDepth", 0.5);
            // Grain behaviour: 0 is Moving, 1 Texturized. Brushes from before Texturized existed
            // have no such setting, and their grain moves. Movement is a setting of moving grain
            // (100% rolls it along the stroke), not a sign of texturized grain.
            b.grain_moving = n("textureApplication", 0.0) < 0.5;
            let (scale, w) = (n("textureScale", 1.0).clamp(0.05, 10.0), g.mips[0].0 as f32);
            b.grain_scale = if b.grain_moving {
                // Moving grain lives inside the stamp: one repetition spans `scale` brush widths
                // (the engine sizes followed grain against a 50 px brush).
                (scale * 22.0 / w).clamp(0.02, 50.0)
            } else {
                // Texturized grain lies on the paper: one repetition covers about 400 px at scale 1,
                // whatever the image's resolution.
                (scale * 400.0 / w).clamp(0.05, 20.0)
            };
            b.grain_multiply = true;
        }
        b.grain = grain;
        // Stroke path and stabilisation.
        b.spacing_jitter = unit("plotSpacingJitter", 0.0);
        b.falloff = unit("dynamicsFalloff", 0.0);
        b.stabilize = 0.0;
        b.motion_filter = 0.0;
        b.motion_expression = unit("plotFFTSmoothingBias", 0.0);
        b.p_smoothing = unit("dynamicsPressureSmoothing", 0.0);
        // Taper lengths are shares of a stroke; a few hundred pixels is what they look like.
        let pencil = self.num("pencilTaperStartLength").is_some();
        let (ts, te) = if pencil { ("pencilTaperStartLength", "pencilTaperEndLength") } else { ("taperStartLength", "taperEndLength") };
        b.taper = unit(ts, 0.0) * 300.0;
        b.taper_end = unit(te, 0.0) * 300.0;
        b.tip_size = 1.0 - unit(if pencil { "pencilTaperSize" } else { "taperSize" }, 0.85);
        b.tip_opacity = 1.0 - unit(if pencil { "pencilTaperOpacity" } else { "taperOpacity" }, 0.0);
        b.taper_classic = !self.flag("taperShape");
        // Shape.
        b.roundness_jitter = unit("jitterShapeRoundness", 0.0);
        b.count_jitter = unit("shapeCountJitter", 0.0);
        b.flip_x = self.flag("shapeFlipXJitter");
        b.flip_y = self.flag("shapeFlipYJitter");
        b.random_start = self.flag("shapeRandomise");
        b.oriented = self.flag("oriented");
        // Grain.
        b.grain_rotation = n("textureRotation", 0.0).clamp(-180.0, 180.0);
        b.grain_contrast = n("textureContrast", 0.0).clamp(-1.0, 3.0);
        b.grain_brightness = n("textureBrightness", 0.0).clamp(-1.0, 1.0);
        b.grain_follow_size = b.grain_moving || !self.flag("texturizedGrainFollowsCamera") && n("textureZoom", 1.0) > 1.0;
        b.grain_movement = n("textureMovement", 0.5).clamp(0.0, 3.0);
        // textureOrientation is set on Procreate's own charcoals, whose grain stays even on
        // curves: turning the grain with the stroke would swirl it there. It is left to the user.
        b.grain_rot_follow = false;
        b.grain_depth_min = 1.0 - unit("grainDepthMinimum", 0.0);
        b.grain_depth_jitter = unit("grainDepthJitter", 0.0);
        b.grain_auto_offset = self.flag("textureOffsetJitter");
        // Procreate's grain blend modes, by number; the ones without an equivalent multiply.
        if b.grain.is_some() {
            b.grain_blend = Some(match n("grainBlendMode", 1.0) as i32 {
                0 => GrainBlend::Subtract, 3 | 8 => GrainBlend::LinearBurn, 10 => GrainBlend::ColorBurn, 11 => GrainBlend::Overlay,
                17 => GrainBlend::SoftLight, 18 | 23 => GrainBlend::LinearLight, _ => GrainBlend::Multiply,
            });
        }
        b.stamp_hardness = 0.0;
        b.filter = match n("shapeFilterMode", 0.0) as i32 { _ if !self.flag("shapeFilter") && self.get("shapeFilter").is_some() => crate::brush_engine::Filter::None, 1 => crate::brush_engine::Filter::Improved, _ => crate::brush_engine::Filter::Classic };
        b.wet_jitter = unit("dynamicsWetnessJitter", 0.0);
        b.luminance = self.flag("blendGammaCorrect");
        b.tilt_flow = unit("dynamicsTiltFlow", 0.0);
        b.tilt_bleed = unit("dynamicsTiltBleed", 0.0);
        // Rendering.
        b.glaze = if self.flag("renderingMaxTransfer") { Glaze::Heavy } else if self.flag("renderingModulatedTransfer") { Glaze::Uniform } else { Glaze::Light };
        b.burnt_edges = unit("burntEdgesAmount", 0.0);
        // Wet mix.
        b.charge = unit("dynamicsLoad", 1.0).max(0.05);
        b.blur = unit("dynamicsBlur", 0.0);
        b.grade = unit("dynamicsPressureMix", 0.0);
        // Colour dynamics.
        b.hue_jitter = unit("dynamicsJitterHue", 0.0);
        b.sat_jitter = unit("dynamicsJitterSaturation", 0.0);
        b.light_jitter = unit("dynamicsJitterLightness", 0.0);
        b.dark_jitter = unit("dynamicsJitterDarkness", 0.0);
        b.stroke_hue_jitter = unit("dynamicsJitterStrokeHue", 0.0);
        b.stroke_sat_jitter = unit("dynamicsJitterStrokeSaturation", 0.0);
        b.stroke_light_jitter = unit("dynamicsJitterStrokeLightness", 0.0);
        b.stroke_dark_jitter = unit("dynamicsJitterStrokeDarkness", 0.0);
        b.secondary_jitter = unit("jitterSecondary", 0.0);
        b.p_hue = unit("dynamicsPressureHue", 0.0);
        b.p_sat = unit("dynamicsPressureSaturation", 0.0);
        b.p_light = unit("dynamicsPressureBrightness", 0.0);
        b.p_secondary = unit("dynamicsPressureSecondaryColor", 0.0);
        // Tilt.
        b.tilt_angle = n("dynamicsTiltAngle", 0.0).to_degrees().clamp(0.0, 90.0);
        b.tilt_size = unit("dynamicsTiltSize", 0.0);
        b.tilt_opacity = unit("dynamicsTiltOpacity", 0.0);
        b.tilt_azimuth = self.flag("shapeAzimuth");
        // Limits: Procreate's sliders go from minSize to maxSize, in the same unit as the size.
        b.min_size = (unit("minSize", 0.0) * max * 100.0).clamp(0.5, b.size);
        b.min_opacity = unit("minOpacity", 0.0).min(b.opacity);
        b.author = self.text("authorName").unwrap_or_default();
        let b = b.sane();
        let mut b = b;
        b.blend = match n("blendMode", 0.0) as i32 {
            1 => Blend::Multiply, 2 => Blend::Screen, 3 => Blend::Add, 4 => Blend::Lighten, 9 => Blend::ColorDodge,
            8 | 10 => Blend::ColorBurn, 11 => Blend::Overlay, 17 => Blend::SoftLight, 19 => Blend::Darken,
            _ => Blend::Normal,
        };
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn image(rle: bool) -> Vec<u8> {
        let mut v = vec![];
        for n in [0u32, 0, 2, 4] { v.extend(n.to_be_bytes()) }
        v.extend(8u16.to_be_bytes());
        if rle {
            v.push(1);
            v.extend([0, 2, 0, 5]);
            v.extend([0xFD, 200]); // 4 x 200
            v.extend([3, 1, 2, 3, 4]);
        } else {
            v.push(0);
            v.extend([200, 200, 200, 200, 1, 2, 3, 4]);
        }
        v
    }
    #[test]
    fn abr_v2_sampled_and_computed() {
        let mut body = vec![0, 0, 0, 0, 0, 25];
        body.extend(2u32.to_be_bytes());
        body.extend([0, b'A', 0, 0, 1]);
        body.extend([0; 8]);
        body.extend(image(true));
        let mut f = vec![0, 2, 0, 2, 0, 2];
        f.extend((body.len() as u32).to_be_bytes());
        f.extend(body);
        f.extend([0, 1, 0, 0, 0, 14, 0, 0, 0, 0, 0, 30, 0, 50, 0, 80, 0, 45, 0, 60]);
        let b = parse_abr(&f, "x").unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].name, "A");
        assert_eq!(b[0].tip.as_ref().unwrap().mips[0], (4, 2, vec![200, 200, 200, 200, 1, 2, 3, 4]));
        assert_eq!((b[1].size, b[1].roundness, b[1].hardness, b[1].spacing), (50.0, 0.8, 0.6, 0.3));
    }
    fn key(k: &str) -> Vec<u8> {
        let mut v = if k.len() == 4 { 0u32 } else { k.len() as u32 }.to_be_bytes().to_vec();
        v.extend(k.bytes());
        v
    }
    fn text(s: &str) -> Vec<u8> {
        let mut v = (s.len() as u32).to_be_bytes().to_vec();
        v.extend(s.bytes().flat_map(|c| [0, c]));
        v
    }
    fn obj(items: &[(&str, &[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut v = text("");
        v.extend(key("null"));
        v.extend((items.len() as u32).to_be_bytes());
        for (k, t, d) in items {
            v.extend(key(k));
            v.extend(*t);
            v.extend(d);
        }
        v
    }
    #[test]
    fn abr_v6_with_descriptor() {
        let uuid = "12345678-1234-1234-1234-123456789abc";
        let pct = |v: f64| [b"#Prc".to_vec(), v.to_be_bytes().to_vec()].concat();
        let mut e = vec![36];
        e.extend(uuid.bytes());
        e.extend([0; 264]);
        e.extend(image(false));
        let mut samp = (e.len() as u32).to_be_bytes().to_vec();
        samp.extend(&e);
        samp.resize(samp.len().next_multiple_of(4), 0);
        let tip = obj(&[("Dmtr", b"UntF", pct(40.0)), ("Spcn", b"UntF", pct(15.0)), ("sampledData", b"TEXT", text(uuid))]);
        let sz = obj(&[("bVTy", b"long", 2u32.to_be_bytes().to_vec()), ("jitter", b"UntF", pct(30.0))]);
        let preset = obj(&[
            ("Nm  ", b"TEXT", text("Chalk")), ("Brsh", b"Objc", tip), ("useTipDynamics", b"bool", vec![1]),
            ("szVr", b"Objc", sz), ("minimumDiameter", b"UntF", pct(20.0)), ("Wtdg", b"bool", vec![1]),
        ]);
        let mut list = 1u32.to_be_bytes().to_vec();
        list.extend(b"Objc");
        list.extend(preset);
        let mut desc = 16u32.to_be_bytes().to_vec();
        desc.extend(obj(&[("Brsh", b"VlLs", list)]));
        let mut f = vec![0, 6, 0, 2];
        for (k, d) in [(b"samp", samp), (b"desc", desc)] {
            f.extend(b"8BIM");
            f.extend(k);
            f.extend((d.len() as u32).to_be_bytes());
            f.extend(&d);
            f.resize(f.len().next_multiple_of(4), 0);
        }
        let b = parse_abr(&f, "x").unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].name.as_str(), b[0].size, b[0].spacing), ("Chalk", 40.0, 0.15));
        assert!((b[0].p_size - 0.8).abs() < 1e-5 && (b[0].size_jitter - 0.3).abs() < 1e-5);
        assert!(b[0].wet_edges > 0.0 && b[0].tip.is_some());
    }
    #[test]
    fn truncated_or_hostile_input_is_an_error_not_a_panic() {
        for n in 0..64 {
            let _ = parse_abr(&vec![n; n as usize], "x");
            let _ = parse_procreate(&vec![n; n as usize], "x");
        }
        let mut f = vec![0, 6, 0, 2];
        f.extend(b"8BIMsamp");
        f.extend([0xFF; 40]);
        let _ = parse_abr(&f, "x");
    }
    #[test]
    fn procreate_brushset() {
        let mut root = Dictionary::new();
        root.insert("name".into(), Value::Uid(Uid::new(2)));
        root.insert("plotSpacing".into(), Value::Real(0.2));
        root.insert("dynamicsPressureSize".into(), Value::Real(0.7));
        root.insert("grainDepth".into(), Value::Real(0.4));
        let mut top = Dictionary::new();
        top.insert("root".into(), Value::Uid(Uid::new(1)));
        let mut d = Dictionary::new();
        d.insert("$top".into(), Value::Dictionary(top));
        d.insert("$objects".into(), Value::Array(vec![
            Value::String("$null".into()), Value::Dictionary(root), Value::String("Dry Ink".into()),
        ]));
        let mut arch = vec![];
        Value::Dictionary(d).to_writer_binary(&mut arch).unwrap();
        let mut png = Cursor::new(vec![]);
        image::GrayImage::from_pixel(8, 8, image::Luma([180])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        for (n, data) in [("U1/Brush.archive", &arch), ("U1/Shape.png", png.get_ref()), ("U1/Grain.png", png.get_ref())] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        let file = z.finish().unwrap().into_inner();
        let b = parse_procreate(&file, "set").unwrap().brushes;
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].name, "Dry Ink");
        assert!((b[0].spacing - 0.2).abs() < 1e-6 && (b[0].p_size - 0.7).abs() < 1e-6 && (b[0].grain_depth - 0.4).abs() < 1e-6);
        assert_eq!(b[0].tip.as_ref().unwrap().mips[0].2[0], 255, "a stamp's densest point paints fully");
        assert_eq!(b[0].grain.as_ref().unwrap().mips[0].2[0], 180, "a grain keeps its values");
    }

    // ---- variations found in real files
    use plist::{Dictionary, Uid, Value};
    fn archive(keys: &[(&str, Value)]) -> Vec<u8> {
        let mut objects = vec![Value::String("$null".into()), Value::Boolean(false)];
        let mut root = Dictionary::new();
        for (k, v) in keys {
            if let Value::String(_) = v { root.insert(k.to_string(), Value::Uid(Uid::new(objects.len() as u64))); objects.push(v.clone()) } else { root.insert(k.to_string(), v.clone()); }
        }
        objects[1] = Value::Dictionary(root);
        let mut top = Dictionary::new();
        top.insert("root".into(), Value::Uid(Uid::new(1)));
        let mut d = Dictionary::new();
        d.insert("$top".into(), Value::Dictionary(top));
        d.insert("$objects".into(), Value::Array(objects));
        let mut v = vec![];
        Value::Dictionary(d).to_writer_binary(&mut v).unwrap();
        v
    }
    fn named(n: &str) -> Vec<u8> { archive(&[("name", Value::String(n.into()))]) }
    fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        for (n, d) in files { z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap(); z.write_all(d).unwrap() }
        z.finish().unwrap().into_inner()
    }
    fn png(f: impl Fn(u32, u32) -> [u8; 2]) -> Vec<u8> {
        let mut c = Cursor::new(vec![]);
        image::GrayAlphaImage::from_fn(64, 64, |x, y| image::LumaA(f(x, y))).write_to(&mut c, image::ImageFormat::Png).unwrap();
        c.into_inner()
    }
    fn disc(x: u32, y: u32) -> bool { (x as f32 - 31.5).hypot(y as f32 - 31.5) < 28.0 }
    fn round() -> Vec<u8> { png(|x, y| [if disc(x, y) { 255 } else { 0 }, 255]) }
    /// Pixels a brush leaves on an empty canvas.
    fn ink(b: &Brush) -> usize {
        let mut px = vec![0; 200 * 100 * 4];
        let mut s = crate::brush_engine::Stroke::new(b, [0, 0, 0, 255], 200, 100, &px);
        for i in 0..=30 { s.add(&mut px, 20.0 + i as f32 * 5.0, 50.0, 0.8, 0.016); }
        s.finish(&mut px, 170.0, 50.0);
        px.chunks(4).filter(|p| p[3] > 30).count()
    }
    #[test]
    fn a_modern_brush_naming_built_in_textures_imports_and_paints() {
        // Keys and values of a brush exported by a recent Procreate: no images, zero stamps, a
        // boolean azimuth, full grain depth.
        let (t, r) = (|s: &str| Value::String(s.into()), Value::Real);
        let a = archive(&[
            ("name", t("2B")), ("bundledShapePath", t("Brush-Artery-Charcoal-Soft.jpg")), ("bundledGrainPath", t("Brush-Artery-Charcoal-Vine.jpg")),
            ("shapeCount", r(0.0)), ("shapeAzimuth", Value::Boolean(true)), ("grainDepth", r(1.0)), ("textureScale", r(2.37)), ("maxSize", r(7.45)),
            ("paintSize", r(0.061)), ("plotSpacing", r(0.0728)), ("dynamicsPressureOpacity", r(0.68)), ("dynamicsWetAccumulation", r(0.5)), ("version", Value::Integer(4.into())),
        ]);
        let r = parse_procreate(&zipped(&[("QuickLook/Thumbnail.png", b"x"), ("Brush.archive", &a)]), "file").unwrap();
        let b = &r.brushes[0];
        assert_eq!((r.brushes.len(), b.name.as_str(), b.count, b.angle), (1, "2B", 1, 0.0));
        assert!(b.tip.is_some() && b.grain.is_some() && (b.size - 45.4).abs() < 1.0);
        assert!(ink(b) > 1500, "{}", ink(b));
        assert!(r.notes.iter().any(|n| n.contains("built into Procreate")));
    }
    #[test]
    fn procreate_charcoal_keeps_its_rolling_grain() {
        // The settings of Procreate's 2B Compressed charcoal that decide its grain.
        let (t, r, i) = (|s: &str| Value::String(s.into()), Value::Real, |n: i64| Value::Integer(n.into()));
        let a = archive(&[
            ("name", t("2B Compressed")), ("bundledShapePath", t("Brush-Artery-Charcoal-Soft.jpg")), ("bundledGrainPath", t("Brush-Artery-Charcoal-Vine.jpg")),
            ("textureApplication", i(0)), ("textureMovement", r(1.0)), ("textureScale", r(2.369)), ("textureZoom", r(1.0)), ("textureOrientation", i(1)),
            ("texturizedGrainFollowsCamera", Value::Boolean(true)), ("grainDepth", r(1.0)), ("grainBlendMode", i(1)), ("textureOffsetJitter", Value::Boolean(true)),
            ("maxSize", r(7.45)), ("paintSize", r(0.061)), ("plotSpacing", r(0.0728)), ("shapeScatter", r(0.152)), ("shapeRandomise", Value::Boolean(true)),
            ("dynamicsPressureOpacity", r(0.683)), ("pencilTaperStartLength", r(0.188)), ("pencilTaperEndLength", r(0.272)), ("pencilTaperOpacity", r(1.0)), ("pencilTaperSize", r(0.0)),
        ]);
        let b = &parse_procreate(&zipped(&[("Brush.archive", &a)]), "s").unwrap().brushes[0];
        // Moving grain rolling with the pen, sized with the brush, fine against it, not paper-fixed.
        assert!(b.grain_moving && b.grain_follow_size && !b.grain_rot_follow && (b.grain_movement - 1.0).abs() < 1e-4);
        assert!((b.grain_scale - 2.369 * 22.0 / 256.0).abs() < 1e-3, "{}", b.grain_scale);
        assert_eq!((b.grain_blend, b.grain_depth, b.grain_auto_offset), (Some(GrainBlend::Multiply), 1.0, true));
        // A soft stick and a fine charcoal grain stand in for Procreate's own images.
        let tip = b.tip.as_ref().unwrap();
        let (w, _, d) = &tip.mips[0];
        let row: Vec<u8> = (0..*w).map(|x| d[(w / 2 * w + x) as usize]).collect();
        let soft = row.iter().filter(|v| (20..200).contains(*v)).count();
        assert!(soft > *w as usize / 4, "a soft edge: {soft} of {w}");
        assert!(std::sync::Arc::ptr_eq(b.grain.as_ref().unwrap(), &crate::brush_library::charcoal_grain()));
        // Pressure fades it, and both ends fade out at full size.
        assert!((b.p_opacity - 0.683).abs() < 1e-3 && b.tip_opacity < 0.01 && b.tip_size > 0.99 && b.taper > 50.0 && b.taper_end > 80.0);
        assert!(!b.grain_moving || ink(b) > 1000, "{}", ink(b));
        // Before Texturized existed, every grain moved.
        let old = archive(&[("name", t("Old")), ("bundledGrainPath", t("Paper.jpg")), ("textureMovement", r(1.0))]);
        assert!(parse_procreate(&zipped(&[("Brush.archive", &old)]), "s").unwrap().brushes[0].grain_moving);
        let tex = archive(&[("name", t("Tex")), ("bundledGrainPath", t("Paper.jpg")), ("textureApplication", i(1))]);
        let b = &parse_procreate(&zipped(&[("Brush.archive", &tex)]), "s").unwrap().brushes[0];
        assert!(!b.grain_moving && !b.grain_follow_size);
    }
    #[test]
    fn deeper_procreate_settings_are_read() {
        let (t, r, f) = (|s: &str| Value::String(s.into()), Value::Real, Value::Boolean);
        let a = archive(&[
            ("name", t("Deep")), ("authorName", t("Somebody")), ("plotSpacingJitter", r(0.4)), ("dynamicsFalloff", r(0.3)), ("plotMovingAverageStabilization", r(0.5)),
            ("plotFFTSmoothingAmount", r(0.6)), ("taperStartLength", r(0.2)), ("taperEndLength", r(0.1)), ("taperSize", r(0.7)), ("shapeFlipXJitter", f(true)),
            ("renderingMaxTransfer", f(true)), ("burntEdgesAmount", r(0.25)), ("dynamicsJitterHue", r(0.3)), ("dynamicsTiltSize", r(0.5)), ("dynamicsLoad", r(0.8)),
        ]);
        let b = &parse_procreate(&zipped(&[("U/Brush.archive", &a), ("U/Shape.png", &round())]), "s").unwrap().brushes[0];
        assert_eq!((b.author.as_str(), b.glaze, b.flip_x, b.flip_y), ("Somebody", Glaze::Heavy, true, false));
        assert!((b.spacing_jitter - 0.4).abs() < 1e-4 && (b.falloff - 0.3).abs() < 1e-4 && b.stabilize == 0.0 && b.motion_filter == 0.0 && b.smoothing == 0.0, "imported brushes never trail behind the pen");
        assert!((b.taper - 60.0).abs() < 0.1 && (b.taper_end - 30.0).abs() < 0.1 && (b.tip_size - 0.3).abs() < 1e-4);
        assert!((b.burnt_edges - 0.25).abs() < 1e-4 && (b.hue_jitter - 0.3).abs() < 1e-4 && (b.tilt_size - 0.5).abs() < 1e-4 && (b.charge - 0.8).abs() < 1e-4);
        assert!(ink(b) > 500, "{}", ink(b));
    }
    #[test]
    fn every_way_of_storing_a_stamp_paints_a_disc() {
        let white = round();
        let black = png(|x, y| [if disc(x, y) { 0 } else { 255 }, 255]);
        let alpha = png(|x, y| [0, if disc(x, y) { 255 } else { 0 }]);
        let faint = png(|x, y| [if disc(x, y) { 60 } else { 0 }, 255]);
        let blank = png(|_, _| [0, 255]);
        let paper = png(|x, y| [if disc(x, y) { 30 } else { 250 }, 255]);
        for (name, shape, inverted) in [("white", &white, false), ("inverted", &black, true), ("alpha", &alpha, false), ("faint", &faint, false), ("blank", &blank, false), ("dark on paper", &paper, false)] {
            let a = archive(&[("name", Value::String(name.into())), ("shapeInverted", Value::Boolean(inverted)), ("paintSize", Value::Real(0.3)), ("plotSpacing", Value::Real(0.1))]);
            let b = parse_procreate(&zipped(&[("U/Brush.archive", &a), ("U/Shape.png", shape)]), "s").unwrap().brushes;
            let t = &b[0].tip.as_ref().unwrap().mips[0].2;
            assert!(t[32 * 64 + 32] > 250, "{name}: the middle paints");
            if name != "blank" { assert!(t[0] < 5, "{name}: the corner does not") }
            assert!(ink(&b[0]) > 2000, "{name} {}", ink(&b[0]));
        }
    }
    #[test]
    fn sets_keep_order_and_skip_dual_and_reset_copies() {
        let (x, y, no, shape) = (named("First"), named("Second"), named("No"), round());
        let mut p = Dictionary::new();
        p.insert("name".into(), Value::String("My set".into()));
        p.insert("brushes".into(), Value::Array(vec![Value::String("ZZ".into()), Value::String("AA".into())]));
        let mut info = vec![];
        Value::Dictionary(p).to_writer_xml(&mut info).unwrap();
        let z = zipped(&[
            ("brushset.plist", &info), ("AA\\Brush.archive", &y), ("AA\\shape.PNG", &shape), ("ZZ/Brush.archive", &x), ("ZZ/Sub01/Brush.archive", &no),
            ("ZZ/Sub01/Shape.png", &shape), ("ZZ/Reset/Brush.archive", &no), ("__MACOSX/ZZ/Brush.archive", &no),
        ]);
        let r = parse_procreate(&z, "file").unwrap();
        assert_eq!(r.brushes.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
        assert!(r.brushes[1].tip.is_some() && r.brushes[0].category.ends_with("My set"));
        // A pack of whole files.
        let pack = zipped(&[("pack/a.brush", &zipped(&[("Brush.archive", &x)])), ("pack/b.brushset", &z), ("pack/bad.brush", b"nope")]);
        let r = parse_procreate(&pack, "pack").unwrap();
        assert!(r.brushes.len() == 3 && r.notes.iter().any(|n| n.contains("bad.brush")), "{:?}", r.notes);
    }
    #[test]
    fn missing_or_damaged_parts_are_survived_and_reported() {
        let (a, shape) = (named("Plain"), round());
        let r = parse_procreate(&zipped(&[("U/Shape.png", &shape)]), "only image").unwrap();
        assert!(r.brushes[0].tip.is_some() && ink(&r.brushes[0]) > 500, "images alone make a brush");
        let r = parse_procreate(&zipped(&[("U/Shape.png", &shape), ("U/Brush.archive", b"garbage")]), "s").unwrap();
        assert!(r.notes[0].contains("damaged settings") && ink(&r.brushes[0]) > 500);
        let r = parse_procreate(&zipped(&[("U/Shape.png", b"broken"), ("U/Brush.archive", &a)]), "s").unwrap();
        assert!(r.notes[0].contains("shape image") && ink(&r.brushes[0]) > 500);
        let fail = |d: &[u8]| parse_procreate(d, "x").err().unwrap();
        let good = zipped(&[("U/Brush.archive", &a)]);
        assert!(fail(&good[..good.len() / 2]).contains("damaged"));
        assert!(fail(b"Rar!....").contains("RAR") && fail(b"<html>").contains("web page") && fail(b"hello").contains("not a Procreate"));
        assert!(fail(&zipped(&[("readme.txt", b"hi")])).contains("no Procreate brush"));
        assert!(fail(&zipped(&[("U/Brush.archive", b"garbage")])).contains("damaged"));
    }
    #[test]
    fn pressure_curves_are_read() {
        let mut c = Dictionary::new();
        c.insert("points".into(), Value::Array(["{0.0, 0.0}", "{0.5, 0.8}", "{1.0, 1.0}"].map(|s| Value::String(s.into())).to_vec()));
        let mut root = Dictionary::new();
        root.insert("dynamicsPressureSize".into(), Value::Real(1.0));
        root.insert("dynamicsPressureSizeCurve".into(), Value::Dictionary(c));
        let v = Value::Dictionary(root);
        let b = Archive::new(&v).unwrap().brush("x".into(), None, None, "s");
        assert!((b.pressure_curve[2] - 0.8).abs() < 1e-4 && (b.pressure_curve[1] - 0.4).abs() < 1e-4);
    }
    #[test]
    fn brushes_stored_as_folders() {
        let d = std::env::temp_dir().join(format!("t2rs-folder-{}.brush", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(import(&d).err().unwrap().contains("iCloud"), "an empty placeholder is explained");
        std::fs::write(d.join("Brush.archive"), named("Dir")).unwrap();
        std::fs::write(d.join("Shape.png"), round()).unwrap();
        assert_eq!(import(&d).unwrap().brushes[0].name, "Dir");
        std::fs::remove_dir_all(d).unwrap();
    }
    /// `T2RS_BRUSH=file cargo test real_brush -- --ignored --nocapture`
    /// A wavy stroke with rising then falling pressure, for looking at.
    #[test]
    #[ignore]
    fn real_brush_picture() {
        let r = import(Path::new(&std::env::var("T2RS_BRUSH").unwrap())).unwrap();
        let (w, h) = (1060u32, 324u32);
        let mut px = vec![0; (w * h * 4) as usize];
        let mut b = r.brushes[0].clone();
        if let Ok(v) = std::env::var("T2RS_SIZE") { b.size = v.parse().unwrap() }
        let b = &b;
        let mut s = crate::brush_engine::Stroke::new(b, [0, 0, 0, 255], w, h, &px);
        for i in 0..=400 {
            let t = i as f32 / 400.0;
            s.add(&mut px, 80.0 + t * 900.0, 162.0 + (t * 9.0).sin() * 70.0, (t * std::f32::consts::PI).sin(), 0.008);
        }
        s.finish(&mut px, 980.0, 162.0 + 9f32.sin() * 70.0);
        let rgba: Vec<u8> = px.chunks(4).flat_map(|p| { let v = 255 - p[3]; [v, v, v, 255] }).collect();
        image::RgbaImage::from_raw(w, h, rgba).unwrap().save(std::env::var("T2RS_OUT").unwrap()).unwrap();
    }
    #[test]
    #[ignore]
    fn real_brush_file() {
        let r = import(Path::new(&std::env::var("T2RS_BRUSH").unwrap())).unwrap();
        for b in &r.brushes {
            println!("{} size {} spacing {} tip {} grain {} ink {}", b.name, b.size, b.spacing, b.tip.is_some(), b.grain.is_some(), ink(b));
            assert!(ink(b) > 200);
        }
        println!("{:?}", r.notes);
    }
}
