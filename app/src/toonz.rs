//! Scenes of Tahoma2D and OpenToonz: `.tnz`, with the Toonz Raster levels (`.tlv`), their palettes
//! (`.tpl`) and the pictures they show. Read only: the scene is then saved as an AniNim one.
//!
//! What AniNim has no place for is left out and listed, never guessed.
use crate::curve::{Channel, Easing, Handle, Interp, Key};
use crate::loop_tool::STOP;
use crate::model::*;
use crate::node_fx::Kind;
use crate::raster_tools::{pack, unpack, Cm, EMPTY};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

type Res<T> = Result<T, String>;

/// Extension of the scenes read here.
pub const EXTENSION: &str = "tnz";
pub fn is_scene(p: &Path) -> bool { p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) }

// ---------------------------------------------------------------- text files

/// `.tnz` and `.tpl` look like XML, with values as words and quoted strings between the tags.
#[derive(Debug, Default)]
struct Node { tag: String, attrs: Vec<(String, String)>, items: Vec<Item> }
#[derive(Debug)]
enum Item { Word(String), Node(Node) }

impl Node {
    fn nodes(&self) -> impl Iterator<Item = &Node> { self.items.iter().filter_map(|i| match i { Item::Node(n) => Some(n), _ => None }) }
    fn words(&self) -> Vec<&str> { self.items.iter().filter_map(|i| match i { Item::Word(w) => Some(w.as_str()), _ => None }).collect() }
    fn get(&self, tag: &str) -> Option<&Node> { self.nodes().find(|n| n.tag == tag) }
    fn attr(&self, k: &str) -> Option<&str> { self.attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str()) }
    fn nums(&self) -> Vec<f32> { self.words().iter().filter_map(|w| w.parse().ok()).filter(|v: &f32| v.is_finite()).collect() }
    fn num(&self, tag: &str) -> Option<f32> { self.get(tag)?.nums().first().copied() }
    fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Node)) { f(self); for n in self.nodes() { n.walk(f) } }
}

fn plain(s: &str) -> String {
    if !s.contains('&') { return s.into() }
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn parse(text: &str) -> Res<Node> {
    let b = text.as_bytes();
    let mut stack = vec![Node::default()];
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            c if c.is_ascii_whitespace() => i += 1,
            b'<' if b[i..].starts_with(b"<!--") => i = text[i..].find("-->").map_or(b.len(), |e| i + e + 3),
            b'<' if matches!(b.get(i + 1), Some(b'?' | b'!')) => i = text[i..].find('>').map_or(b.len(), |e| i + e + 1),
            b'<' if b.get(i + 1) == Some(&b'/') => {
                i = text[i..].find('>').map_or(b.len(), |e| i + e + 1);
                if stack.len() < 2 { return Err("a tag closes that was never opened".into()) }
                let n = stack.pop().unwrap();
                stack.last_mut().unwrap().items.push(Item::Node(n));
            }
            b'<' => {
                i += 1;
                let word = |i: &mut usize| { let s = *i; while *i < b.len() && !b[*i].is_ascii_whitespace() && !matches!(b[*i], b'>' | b'/' | b'=') { *i += 1 } text.get(s..*i).unwrap_or_default().to_string() };
                let mut n = Node { tag: word(&mut i), ..Default::default() };
                let closed = loop {
                    while i < b.len() && b[i].is_ascii_whitespace() { i += 1 }
                    match b.get(i) {
                        None => return Err("the file stops in the middle of a tag".into()),
                        Some(b'>') => { i += 1; break false }
                        Some(b'/') => { i += 1; if b.get(i) == Some(&b'>') { i += 1; break true } }
                        Some(b'=') => i += 1,
                        Some(_) => {
                            let k = word(&mut i);
                            let mut v = String::new();
                            if b.get(i) == Some(&b'=') {
                                i += 1;
                                if let Some(q @ (b'"' | b'\'')) = b.get(i).copied() {
                                    let s = i + 1;
                                    i = s;
                                    while i < b.len() && b[i] != q { i += 1 }
                                    v = plain(text.get(s..i).unwrap_or_default());
                                    i += 1;
                                } else { v = word(&mut i) }
                            }
                            n.attrs.push((k, v));
                        }
                    }
                };
                if stack.len() > 200 { return Err("tags too deep".into()) }
                if closed { stack.last_mut().unwrap().items.push(Item::Node(n)) } else { stack.push(n) }
            }
            b'"' => {
                i += 1;
                let mut s: Vec<u8> = vec![];
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' && matches!(b.get(i + 1), Some(b'"' | b'\\' | b'\'')) { i += 1 }
                    s.push(b[i]);
                    i += 1;
                }
                i += 1;
                stack.last_mut().unwrap().items.push(Item::Word(plain(&String::from_utf8_lossy(&s))));
            }
            _ => {
                let s = i;
                while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'<' && b[i] != b'"' { i += 1 }
                stack.last_mut().unwrap().items.push(Item::Word(plain(&String::from_utf8_lossy(&b[s..i]))));
            }
        }
    }
    while stack.len() > 1 { let n = stack.pop().unwrap(); stack.last_mut().unwrap().items.push(Item::Node(n)) }
    Ok(stack.pop().unwrap())
}

fn read_text(p: &Path) -> Res<Node> {
    let d = std::fs::read(p).map_err(|e| e.to_string())?;
    if d.starts_with(b"TABc") { return Err("compressed file".into()) }
    parse(&String::from_utf8_lossy(&d))
}

// ---------------------------------------------------------------- .tlv

/// LZO1X data of a known unpacked size.
fn lzo(src: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(size.min(1 << 28));
    let mut i = 0usize;
    let mut next = |i: &mut usize| { let b = src.get(*i).copied(); *i += 1; b.map(|b| b as usize) };
    // A length of zero goes on in the bytes that follow.
    fn long(next: &mut impl FnMut(&mut usize) -> Option<usize>, i: &mut usize, base: usize) -> Option<usize> {
        let mut n = base;
        loop { match next(i)? { 0 => n += 255, b => return Some(n + b) } }
    }
    let copy = |out: &mut Vec<u8>, i: &mut usize, n: usize| -> Option<()> { out.extend_from_slice(src.get(*i..i.checked_add(n)?)?); *i += n; (out.len() <= size).then_some(()) };
    // Bytes copied as they are just before: 0 to 3, or 4 for "4 or more".
    let mut state = 0;
    if *src.first()? > 17 {
        i = 1;
        let n = src[0] as usize - 17;
        copy(&mut out, &mut i, n)?;
        state = n.min(4);
    }
    loop {
        let t = next(&mut i)?;
        let (len, dist, tail);
        if t < 16 && state == 0 {
            let n = if t == 0 { long(&mut next, &mut i, 18)? } else { t + 3 };
            copy(&mut out, &mut i, n)?;
            state = 4;
            continue;
        } else if t < 16 {
            let h = next(&mut i)?;
            (len, dist, tail) = if state == 4 { (3, (t >> 2) + (h << 2) + 2049, t & 3) } else { (2, (t >> 2) + (h << 2) + 1, t & 3) };
        } else if t < 64 {
            let mask = if t < 32 { 7 } else { 31 };
            let n = if t & mask == 0 { long(&mut next, &mut i, mask)? } else { t & mask };
            let d = next(&mut i)? | next(&mut i)? << 8;
            let far = if t < 32 { 16384 + ((t & 8) << 11) } else { 1 };
            if t < 32 && far + (d >> 2) == 16384 { break }
            (len, dist, tail) = (n + 2, far + (d >> 2), d & 3);
        } else {
            let h = next(&mut i)?;
            (len, dist, tail) = ((t >> 5) + 1, ((t >> 2) & 7) + (h << 3) + 1, t & 3);
        }
        let from = out.len().checked_sub(dist)?;
        if out.len() + len > size { return None }
        for k in 0..len { let b = out[from + k]; out.push(b) }
        copy(&mut out, &mut i, tail)?;
        state = tail;
    }
    (out.len() == size).then_some(out)
}

/// Number and letters of a drawing: `0004K`.
type Fid = (i32, String);
fn fid(s: &str) -> Fid {
    let n = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    match s[..n].parse() { Ok(v) => (v, s[n..].to_lowercase()), Err(_) => (-2, String::new()) }
}

struct Tlv { data: Vec<u8>, w: u32, h: u32, frames: Vec<(Fid, usize)> }
/// Most pixels of a drawing, against damaged files.
const LARGEST: u64 = 1 << 28;

fn i32_at(d: &[u8], at: usize) -> Option<i32> { Some(i32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?)) }
fn f64_at(d: &[u8], at: usize) -> Option<f64> { Some(f64::from_le_bytes(d.get(at..at.checked_add(8)?)?.try_into().ok()?)) }

impl Tlv {
    fn open(data: Vec<u8>) -> Res<Tlv> {
        let version: u32 = data.get(..5).filter(|m| m.starts_with(b"TLV")).and_then(|m| std::str::from_utf8(&m[3..]).ok()?.parse().ok()).ok_or("not a Toonz Raster level")?;
        if !(10..=15).contains(&version) { return Err(format!("Toonz Raster version {version} is not known")) }
        let head = || -> Option<Tlv> {
            let mut at = 8 + if version >= 14 { 40 } else { 0 };
            let int = |at: &mut usize| { let v = i32_at(&data, *at); *at += 4; v };
            int(&mut at)?;
            let (w, h, n) = (u32::try_from(int(&mut at)?).ok()?, u32::try_from(int(&mut at)?).ok()?, int(&mut at)?);
            if w == 0 || h == 0 || w as u64 * h as u64 > LARGEST || !(0..60_000).contains(&n) { return None }
            let table = if version > 10 { let t = int(&mut at)?; int(&mut at)?; t } else { 0 };
            at += 4;
            let mut frames = vec![];
            if table > 0 {
                at = table as usize;
                for _ in 0..n {
                    let number = int(&mut at)?;
                    let len = if version >= 15 { usize::try_from(int(&mut at)?).ok()? } else { 1 };
                    let letters = String::from_utf8_lossy(data.get(at..at.checked_add(len)?)?).trim_matches('\0').to_lowercase();
                    at += len;
                    frames.push(((number, letters), int(&mut at)? as usize));
                    if version >= 12 { at += 4 }
                }
            } else {
                // One drawing after the other.
                for k in 1..=n {
                    frames.push(((k, String::new()), at));
                    at = at.checked_add(36)?.checked_add(usize::try_from(i32_at(&data, at + 16)?).ok()?)?;
                }
            }
            Some(Tlv { data: vec![], w, h, frames })
        }();
        let mut t = head.ok_or("damaged Toonz Raster level")?;
        t.data = data;
        Ok(t)
    }
    fn dpi(&self) -> Option<f32> {
        let d = f64_at(&self.data, self.frames.first()?.1 + 20)? as f32;
        (d.is_finite() && d > 1.0).then_some(d)
    }
    /// The picture, top row first; the file has the bottom one first, and only the drawn part.
    fn drawing(&self, at: usize) -> Option<Cm> {
        let d = &self.data;
        let v = |i: usize| i32_at(d, at + 4 * i).and_then(|v| usize::try_from(v).ok());
        let (x0, y0, lx, ly, len) = (v(0)?, v(1)?, v(2)?, v(3)?, v(4)?);
        let mut c = Cm::new(self.w, self.h);
        if lx == 0 || ly == 0 { return Some(c) }
        let (w, h) = (self.w as usize, self.h as usize);
        if x0.checked_add(lx)? > w || y0.checked_add(ly)? > h { return None }
        let packed = d.get(at + 36..(at + 36).checked_add(len)?)?;
        // The size once more, and the kind of pixels: 2 is colour-mapped.
        if (i32_at(packed, 0)?, i32_at(packed, 4)?, i32_at(packed, 8)?) != (lx as i32, ly as i32, 2) { return None }
        let px = lzo(&packed[12..], lx * ly * 4)?;
        let out = c.px.edit();
        for (y, row) in px.chunks_exact(lx * 4).enumerate() {
            let to = (h - 1 - y0 - y) * w + x0;
            for (o, p) in out[to..to + lx].iter_mut().zip(row.chunks_exact(4)) {
                *o = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                // Nothing drawn, whatever the ink number left there.
                if *o & 0xfffff == EMPTY { *o = EMPTY }
            }
        }
        c.px.trim();
        Some(c)
    }
}

/// Styles after the first one, which is "nothing" in both programs. True when some are more than
/// a flat colour (textures, brushes…): they keep their colour only.
fn palette(n: &Node) -> Option<(Vec<[u8; 4]>, bool)> {
    let root = if n.tag == "palette" { n } else { n.get("palette")? };
    let mut rich = false;
    let list = root.get("styles")?.nodes().map(|s| {
        let w = s.words();
        // name, or |global name and @original name first; then the type; then its settings.
        let mut i = 0;
        if w.first().is_some_and(|w| w.len() == 2 && w.starts_with('_')) { i += 1 }
        if w.get(i).is_some_and(|w| w.starts_with('|')) { i += 1; if w.get(i).is_some_and(|w| w.starts_with('@')) { i += 1 } }
        if w.get(i).is_some_and(|w| !w.starts_with(|c: char| c.is_ascii_digit())) { i += 1 }
        rich |= w.get(i).is_some_and(|k| *k != "3");
        let rest: Vec<Option<u8>> = w.iter().skip(i + 1).map(|w| w.parse().ok()).collect();
        rest.windows(4).find_map(|c| Some([c[0]?, c[1]?, c[2]?, c[3]?])).unwrap_or([0, 0, 0, 255])
    }).skip(1).collect();
    Some((list, rich))
}

// ---------------------------------------------------------------- levels

struct Source { kind: LevelKind, dpi: Option<f32>, size: [u32; 2], ids: HashMap<Fid, u32>, drawings: BTreeMap<u32, Drawing>, palette: Vec<[u8; 4]> }

/// Numbers in AniNim: the same, except for drawings with a letter or numbered 0.
fn number(ids: &mut HashMap<Fid, u32>, all: &[Fid]) {
    let mut next = all.iter().map(|f| f.0.max(0) as u32).max().unwrap_or(0) + 1;
    for f in all {
        let n = if f.0 > 0 && f.1.is_empty() { f.0 as u32 } else { next += 1; next - 1 };
        ids.insert(f.clone(), n);
    }
}

/// Where a path of the scene is: `+drawings\A.tlv` is in the project's folder, some way above the
/// scene's.
fn locate(scene: &Path, path: &str) -> Option<(PathBuf, String)> {
    let p = path.replace('\\', "/");
    let (dir, file) = p.rsplit_once('/').unwrap_or(("", &p));
    let there = |d: &Path| if file.contains("..") { d.is_dir() && !sequence(d, file).is_empty() } else { d.join(file).is_file() };
    let own = scene.parent()?;
    let inside = dir.trim_start_matches('+').trim_start_matches("$scenefolder").trim_start_matches('/');
    let mut places = vec![];
    if !dir.starts_with('+') && !dir.starts_with('$') && !dir.is_empty() { places.push(PathBuf::from(dir)) }
    for up in own.ancestors().take(5) { places.push(up.join(inside)) }
    places.push(own.to_path_buf());
    places.into_iter().find(|d| there(d)).map(|d| (d, file.to_string()))
}
/// Pictures of a sequence `name..ext`.
fn sequence(dir: &Path, file: &str) -> Vec<(Fid, PathBuf)> {
    let Some((stem, ext)) = file.split_once("..") else { return vec![] };
    let (stem, ext) = (stem.to_lowercase(), format!(".{}", ext.to_lowercase()));
    let mut v: Vec<(Fid, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let mid = n.strip_prefix(&stem)?.strip_suffix(&ext)?;
        let f = fid(mid.strip_prefix(['.', '_'])?);
        (f.0 >= 0).then(|| (f, e.path()))
    }).collect();
    v.sort();
    v
}

/// Dots per inch written in a PNG or a JPEG.
fn picture_dpi(p: &Path) -> Option<f32> {
    use std::io::Read;
    let mut d = vec![];
    std::fs::File::open(p).ok()?.take(4096).read_to_end(&mut d).ok()?;
    let be = |at: usize, n: usize| d.get(at..at + n).map(|b| b.iter().fold(0u32, |v, b| v << 8 | *b as u32));
    let v = if d.starts_with(b"\x89PNG") {
        let at = d.windows(4).position(|w| w == b"pHYs")? + 4;
        if be(at + 8, 1)? != 1 { return None }
        be(at, 4)? as f32 * 0.0254
    } else {
        let at = d.windows(5).position(|w| w == b"JFIF\0")? + 7;
        be(at + 1, 2)? as f32 * match be(at, 1)? { 1 => 1.0, 2 => 2.54, _ => return None }
    };
    (v > 1.0).then_some(v)
}

/// Memory every drawing of the scene may take, those no frame shows included.
const ROOM: u64 = 1536 << 20;

struct Wanted<'a> { path: &'a str, name: String, dpi: Option<f32>, used: BTreeSet<Fid> }

fn load_level(scene: &Path, w: &Wanted, room: bool, notes: &mut Vec<String>) -> Option<Source> {
    let Some((dir, file)) = locate(scene, w.path) else { notes.push(format!("{}: file not found ({})", w.name, w.path)); return None };
    let full = dir.join(&file);
    let ext = full.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut s = Source { kind: LevelKind::Raster, dpi: w.dpi, size: [0; 2], ids: HashMap::new(), drawings: BTreeMap::new(), palette: vec![INK] };
    if ext == "tlv" {
        let t = match std::fs::read(&full).map_err(|e| e.to_string()).and_then(Tlv::open) { Ok(t) => t, Err(e) => { notes.push(format!("{}: {e}", w.name)); return None } };
        s.kind = LevelKind::Toonz;
        s.size = [t.w, t.h];
        s.dpi = w.dpi.or(t.dpi());
        number(&mut s.ids, &t.frames.iter().map(|f| f.0.clone()).collect::<Vec<_>>());
        let list: Vec<_> = t.frames.iter().filter(|f| room || w.used.contains(&f.0)).collect();
        if list.len() < t.frames.len() { notes.push(format!("{}: {} drawings that no frame shows were left out, to spare memory", w.name, t.frames.len() - list.len())) }
        let read: Vec<_> = list.par_iter().map(|f| (s.ids[&f.0], t.drawing(f.1))).collect();
        let bad = read.iter().filter(|r| r.1.is_none()).count();
        if bad > 0 { notes.push(format!("{}: {bad} damaged drawing(s)", w.name)) }
        s.drawings = read.into_iter().filter_map(|(n, c)| Some((n, Drawing::Toonz(Arc::new(c?))))).collect();
        match read_text(&full.with_extension("tpl")).ok().as_ref().and_then(palette) {
            Some((p, rich)) => {
                if !p.is_empty() { s.palette = p }
                if rich { notes.push(format!("{}: textured styles keep their color only", w.name)) }
            }
            None => {
                // Something to see the drawings with.
                let most = s.drawings.values().filter_map(|d| match d { Drawing::Toonz(c) => c.px.stored().iter().map(|p| { let (i, q, _) = unpack(*p); i.max(q) }).max(), _ => None }).max().unwrap_or(1);
                s.palette = vec![INK; most.max(1) as usize];
                notes.push(format!("{}: palette not found, everything is black", w.name));
            }
        }
        return Some(s);
    }
    if !crate::media::IMAGES.contains(&&*ext) { notes.push(format!("{}: .{ext} levels are not read yet", w.name)); return None }
    let files = if file.contains("..") { sequence(&dir, &file) } else { w.used.iter().map(|f| (f.clone(), full.clone())).collect() };
    number(&mut s.ids, &files.iter().map(|f| f.0.clone()).collect::<Vec<_>>());
    for (f, p) in files.iter().filter(|f| w.used.contains(&f.0)) {
        match crate::media::image(p) {
            Ok(pm) => {
                s.size = [pm.width(), pm.height()];
                s.dpi = s.dpi.or_else(|| picture_dpi(p));
                s.drawings.insert(s.ids[f], Drawing::Raster(Arc::new(Raster::of(pm.width(), pm.height(), pm.take()))));
            }
            Err(e) => notes.push(format!("{}: {e}", p.display())),
        }
    }
    Some(s)
}

// ---------------------------------------------------------------- movement

#[derive(Clone, Copy, PartialEq, Debug)]
enum Move { Constant, Linear, Speed, Ease, Percent, Exponential }
#[derive(Clone, Debug)]
struct Point { frame: f32, value: f32, kind: Move, step: f32, linked: bool, left: (f32, f32), right: (f32, f32) }
#[derive(Clone, Debug, Default)]
struct Param { default: f32, keys: Vec<Point>, cycle: bool }

impl Param {
    fn read(n: Option<&Node>, default: f32, notes: &mut BTreeSet<String>) -> Param {
        let mut p = Param { default, ..Default::default() };
        let Some(n) = n else { return p };
        p.default = n.num("default").unwrap_or(default);
        p.cycle = n.get("cycle").is_some();
        for k in n.get("keyframes").into_iter().flat_map(|k| k.nodes()) {
            let kind = match k.tag.as_str() {
                "C" => Move::Constant, "L" => Move::Linear, "S" => Move::Speed, "E" => Move::Ease, "Ep" => Move::Percent, "Exp" => Move::Exponential,
                _ => { notes.insert("Expressions and curves read from files are not kept".into()); Move::Linear }
            };
            let (v, prev) = (k.nums(), k.get("prev").map(|p| p.nums()).unwrap_or_default());
            // An expression gives no value: the one before the key, then.
            let Some(frame) = v.first().copied() else { continue };
            let value = v.get(1).filter(|_| matches!(k.tag.as_str(), "C" | "L" | "S" | "E" | "Ep" | "Exp")).or(prev.first()).copied().unwrap_or(p.default);
            let at = |v: &[f32], i: usize| v.get(i).copied().unwrap_or(0.0);
            p.keys.push(Point { frame, value, kind, step: k.attr("step").and_then(|s| s.parse().ok()).unwrap_or(1.0), linked: k.attr("lnk") != Some("no"), left: (at(&prev, 1), at(&prev, 2)), right: (at(&v, 2), at(&v, 3)) });
        }
        p.keys.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        p.keys.dedup_by(|b, a| b.frame == a.frame);
        p
    }
    fn still(&self) -> Option<f32> {
        let v = self.keys.first().map_or(self.default, |k| k.value);
        self.keys.iter().all(|k| k.value == v && k.left.1 == 0.0 && k.right.1 == 0.0).then_some(v)
    }
    /// Another value for each one: `v * k + add`.
    fn map(&self, k: f32, add: f32) -> Param {
        let mut p = self.clone();
        p.default = p.default * k + add;
        for q in &mut p.keys { q.value = q.value * k + add; q.left.1 *= k; q.right.1 *= k }
        p
    }
    /// Two scales that multiply. Both moving: a key on each frame.
    fn times(&self, o: &Param) -> Param {
        if let Some(v) = o.still() { if !(self.keys.is_empty() && !o.keys.is_empty()) { return self.map(v, 0.0) } }
        if let Some(v) = self.still() { return o.map(v, 0.0) }
        let (mut a, mut b) = (Channel::new("", [0; 3], 0.0, -1e9, 1e9), Channel::new("", [0; 3], 0.0, -1e9, 1e9));
        self.fill(&mut a);
        o.fill(&mut b);
        let ends = |p: &Param| (p.keys[0].frame, p.keys[p.keys.len() - 1].frame);
        let ((s, e), (t, f)) = (ends(self), ends(o));
        let (s, e) = (s.min(t).floor() as i32, e.max(f).ceil() as i32);
        let keys = (s..=e).map(|f| f as f32).map(|frame| Point { frame, value: a.eval(frame) * b.eval(frame), kind: Move::Linear, step: 1.0, linked: false, left: (0.0, 0.0), right: (0.0, 0.0) }).collect();
        Param { default: self.default * o.default, keys, cycle: self.cycle || o.cycle }
    }
    /// Slope of the way from key `i` to the next one, at its start or its end.
    fn slope(&self, i: usize, end: bool) -> f32 {
        let (a, b) = (&self.keys[i], &self.keys[i + 1]);
        let eased = if end { b.left.0 != 0.0 } else { a.right.0 != 0.0 };
        match a.kind { Move::Constant => 0.0, Move::Ease | Move::Percent if eased => 0.0, _ => (b.value - a.value) / (b.frame - a.frame).max(1e-3) }
    }
    fn fill(&self, c: &mut Channel) {
        c.default = self.default;
        let n = self.keys.len();
        let auto = (Handle::AutoClamped, (0.0, 0.0));
        let mut sides = vec![(auto, auto, Interp::Linear); n];
        for i in 0..n.saturating_sub(1) {
            let (a, b) = (&self.keys[i], &self.keys[i + 1]);
            let d = b.frame - a.frame;
            let handles = match a.kind {
                Move::Constant => { sides[i].2 = Interp::Constant; continue }
                Move::Linear => continue,
                Move::Speed => {
                    let (mut r, mut l) = (a.right, b.left);
                    // A linked handle follows the straight side of its key.
                    if a.linked && i > 0 && self.keys[i - 1].kind != Move::Speed { r.1 = r.0 * self.slope(i - 1, true) }
                    if b.linked && i + 2 < n && b.kind != Move::Speed { l.1 = l.0 * self.slope(i + 1, false) }
                    (r, l)
                }
                Move::Ease | Move::Percent => {
                    let k = if a.kind == Move::Percent { d * 0.01 } else { 1.0 };
                    let (mut p, mut q) = (a.right.0.max(0.0) * k, (-b.left.0).max(0.0) * k);
                    if p + q > d { p = ((p + d - q) / 2.0).clamp(0.0, d); q = d - p }
                    // Two arcs and a line between them, as a single curve. With an arc on each side:
                    // as bent as they are. With one only, the other side leaves along the line,
                    // with handle lengths found by trying them all.
                    let speed = 1.0 / (d - (p + q) / 2.0).max(1e-3);
                    let both = p > 0.0 && q > 0.0;
                    let mix = |t: [f32; 4], x: f32| { let at = [0.0, 0.4, 0.7, 1.0]; let i = if x < 0.4 { 0 } else if x < 0.7 { 1 } else { 2 }; t[i] + (t[i + 1] - t[i]) * (x - at[i]) / (at[i + 1] - at[i]) };
                    let side = |e: f32, other: f32| if both { ((2.0 * e / (3.0 * speed)).sqrt(), 0.0) }
                        else if e > 0.0 { (d * mix([0.0, 0.24, 0.4, 0.4], e / d), 0.0) }
                        else if other > 0.0 { let x = d * mix([0.79, 0.68, 0.36, 0.26], other / d); (x, x * speed * (b.value - a.value)) }
                        else { (0.0, 0.0) };
                    let (r, l) = (side(p, q), side(q, p));
                    (r, (-l.0, -l.1))
                }
                Move::Exponential if a.value > 0.0 && b.value > 0.0 => {
                    let s = (b.value / a.value).ln() / 3.0;
                    ((d / 3.0, a.value * s), (-d / 3.0, -b.value * s))
                }
                Move::Exponential => continue,
            };
            sides[i].2 = Interp::Bezier;
            sides[i].1 = (Handle::Free, handles.0);
            sides[i + 1].0 = (Handle::Free, handles.1);
        }
        for (k, (l, r, interp)) in self.keys.iter().zip(sides) {
            c.insert(Key { id: 0, frame: k.frame, value: k.value, interp, easing: Easing::InOut, lt: l.0, rt: r.0, l: l.1, r: r.1 });
        }
        // Values held for a few frames.
        if let Some(k) = self.keys.iter().find(|k| k.step > 1.0) { c.step = k.step }
        if self.cycle && n > 1 {
            use crate::modifiers::{ModKind, Modifier};
            c.modifiers.push(Modifier::new(ModKind::Cycles { before: 0, after: 0, mirror: false, with_offset: true }));
        }
    }
}

/// A column, peg or camera of the stage schematic.
struct Bar<'a> { node: &'a Node, id: String, parent: String }

/// Offset of a handle, in inches: letters are in a row, B in the middle.
fn handle(h: Option<&str>, notes: &mut BTreeSet<String>) -> f32 {
    match h.unwrap_or("B").as_bytes() {
        [c @ b'A'..=b'Z'] => 8.0 * (*c as f32 - b'B' as f32),
        [c @ b'a'..=b'z'] => 4.0 * (*c as f32 - b'b' as f32),
        [b'H', ..] => { notes.insert("Links through hooks follow the parent's center".into()); 0.0 }
        _ => 0.0,
    }
}

/// `unit`: pixels per inch of the camera. AniNim counts Y downwards.
fn place(o: &mut StageObject, bar: &Bar, unit: f32, notes: &mut BTreeSet<String>) {
    let n = bar.node;
    let mut get = |tag: &str, d: f32| Param::read(n.get(tag), d, notes);
    let (x, y, rot, sc, sx, sy) = (get("x", 0.0), get("y", 0.0), get("rot", 0.0), get("sc", 1.0), get("sx", 1.0), get("sy", 1.0));
    let (shx, shy, z, so) = (get("shx", 0.0), get("shy", 0.0), get("z", 0.0), get("so", 0.0));
    let c = n.get("center").map(|c| c.nums()).unwrap_or_default();
    let c = |i: usize| c.get(i).copied().unwrap_or(0.0);
    let up = n.get("parent");
    let (own, theirs) = (handle(up.and_then(|p| p.attr("handle")), notes), handle(up.and_then(|p| p.attr("parentHandle")), notes));
    let (cx, cy) = (c(0) + own, c(1));
    let ch = &mut o.channels;
    (ch[CENTER_X].default, ch[CENTER_Y].default) = (cx * unit, -cy * unit);
    x.map(unit, (theirs - c(2) - cx) * unit).fill(&mut ch[POS_X]);
    y.map(-unit, (c(3) + cy) * unit).fill(&mut ch[POS_Y]);
    rot.map(-1.0, 0.0).fill(&mut ch[ROT]);
    sx.times(&sc).map(100.0, 0.0).fill(&mut ch[SCALE_X]);
    sy.times(&sc).map(100.0, 0.0).fill(&mut ch[SCALE_Y]);
    shx.map(-1.0, 0.0).fill(&mut ch[SHEAR_X]);
    shy.map(-1.0, 0.0).fill(&mut ch[SHEAR_Y]);
    if z.still() != Some(0.0) { notes.insert("Depth (Z) is not kept: AniNim has no perspective".into()); }
    if so.still() != Some(0.0) { notes.insert("Stacking order (SO) is not kept: layers stay in the order of the columns".into()); }
    if n.num("status").is_some_and(|s| s as i32 & 3 != 0) { notes.insert("Movements along a path and inverse kinematics are not kept".into()); }
}

// ---------------------------------------------------------------- the scene

/// Blend mode of an effect that puts a picture over another.
fn blend(tag: &str) -> Option<usize> {
    let t = tag.trim_start_matches("STD_").trim_start_matches("ino").to_lowercase();
    Some(match t.as_str() {
        "overfx" => 0, "multfx" | "multiplyfx" => 1, "screenfx" => 2, "overlayfx" => 3, "addfx" | "lineardodgefx" => 4, "softlightfx" => 5, "colordodgefx" => 6,
        "minfx" | "darkenfx" => 8, "maxfx" | "lightenfx" => 9, "colorburnfx" => 10, "hardlightfx" => 11, _ => return None,
    })
}

struct Fx<'a> { defs: HashMap<&'a str, &'a Node>, columns: HashMap<&'a str, usize>, notes: &'a mut BTreeSet<String> }
#[derive(Default, Debug, PartialEq)]
struct Way { column: Option<usize>, blend: usize, masks: Vec<(usize, bool)>, below: Vec<String> }
impl<'a> Fx<'a> {
    fn port(&self, n: &'a Node, names: &[&str]) -> Option<&'a str> {
        n.get("ports")?.nodes().find(|p| names.contains(&p.tag.as_str()))?.nodes().find_map(|f| f.attr("id"))
    }
    /// From an effect back to the column it is about.
    fn follow(&mut self, id: &'a str, depth: u32) -> Way {
        if let Some(c) = self.columns.get(id) { return Way { column: Some(*c), ..Default::default() } }
        let Some(n) = self.defs.get(id).copied().filter(|_| depth < 64) else { return Way::default() };
        if let Some(b) = blend(&n.tag) {
            let mut w = self.port(n, &["Source1", "Fore", "Source"]).map(|s| self.follow(s, depth + 1)).unwrap_or_default();
            if b != 0 { w.blend = b }
            // The picture below, when it is not simply everything under this column.
            if let Some(b) = self.port(n, &["Source2", "Back"]) { w.below.push(b.into()) }
            return w;
        }
        let mut w = self.port(n, &["Source", "source", "Source1", "Fore"]).map(|s| self.follow(s, depth + 1)).unwrap_or_default();
        match n.tag.as_str() {
            "inFx" | "outFx" => if let Some(m) = self.port(n, &["Matte"]).map(|s| self.follow(s, depth + 1)).and_then(|m| m.column) { w.masks.push((m, n.tag == "outFx")) },
            t => { self.notes.insert(format!("Effect not kept: {}", t.trim_start_matches("STD_").trim_end_matches("Fx"))); }
        }
        w
    }
}

struct Col<'a> { index: usize, node: &'a Node, cells: Vec<Option<(usize, Fid)>>, stops: BTreeSet<usize> }

/// Frames of a column. Without implicit holds, an empty frame shows nothing.
fn cells<'a>(n: &'a Node, levels: &HashMap<&'a str, usize>, end: usize) -> (Vec<Option<(usize, Fid)>>, BTreeSet<usize>) {
    let (mut v, mut stops): (Vec<Option<(usize, Fid)>>, _) = (vec![], BTreeSet::new());
    for c in n.get("cells").into_iter().flat_map(|c| c.nodes()).filter(|c| c.tag == "cell") {
        let w = c.words();
        let (Some(row), Some(count)) = (w.first().and_then(|w| w.parse::<usize>().ok()), w.get(1).and_then(|w| w.parse::<usize>().ok())) else { continue };
        let Some(l) = c.get("level").and_then(|l| levels.get(l.attr("id")?)) else { continue };
        let (name, inc) = (w.get(2).copied().unwrap_or(""), w.get(3).and_then(|w| w.parse::<i32>().ok()).unwrap_or(0));
        let mut f = fid(name);
        for r in row..(row + count).min(100_000) {
            if v.len() <= r { v.resize(r + 1, None) }
            if name == "x" { stops.insert(r); } else { v[r] = Some((*l, f.clone())) }
            if inc != 0 { f = (f.0 + inc, String::new()) }
        }
    }
    let loops: Vec<usize> = n.get("loops").map(|l| l.nums().iter().map(|v| *v as usize).collect()).unwrap_or_default();
    for l in loops.chunks_exact(2).filter(|l| l[0] <= l[1] && l[1] < 100_000) {
        let (s, e) = (l[0], l[1]);
        for r in e + 1..end.min(100_000) {
            if v.get(r).is_some_and(|c| c.is_some()) || stops.contains(&r) { break }
            if v.len() <= r { v.resize(r + 1, None) }
            let from = s + (r - s) % (e - s + 1);
            // The first frame of a pass may be held from before it.
            v[r] = if from == s { (0..=s).rev().find_map(|k| v[k].clone()) } else { v[from].clone() };
        }
    }
    (v, stops)
}

/// Read a scene. Also what could not be kept, one line each.
pub fn load(path: &Path) -> Res<(Project, Vec<String>)> {
    let root = read_text(path)?;
    let tnz = root.get("tnz").ok_or("not a Tahoma2D or OpenToonz scene")?;
    let sheet = tnz.get("xsheet").ok_or("no Xsheet inside")?;
    let mut notes = BTreeSet::new();
    let mut lines = vec![];
    let end = tnz.attr("framecount").and_then(|f| f.parse::<usize>().ok()).unwrap_or(0);

    // Stage objects, by their name in the file.
    let bars: Vec<Bar> = sheet.get("pegbars").into_iter().flat_map(|p| p.nodes()).filter(|n| n.tag == "pegbar").filter_map(|n| Some(Bar {
        node: n, id: n.attr("id")?.into(), parent: n.get("parent").map(|p| p.attr("id").map_or_else(|| p.words().first().map_or(String::new(), |w| w.to_string()), String::from)).unwrap_or_default(),
    })).collect();
    let bar = |id: &str| bars.iter().find(|b| b.id == id);
    let cameras: Vec<&Bar> = bars.iter().filter(|b| b.id.starts_with("Camera")).collect();
    let main = ["activeboth", "activepreview", "active"].iter().find_map(|k| cameras.iter().find(|b| b.node.attr(k) == Some("yes"))).or(cameras.first()).copied();

    let mut p = Project::new();
    p.remove_column(0);
    p.name = path.file_stem().map_or("scene".into(), |s| s.to_string_lossy().to_string());
    let props = tnz.get("properties");
    let camera = main.map(|b| b.node.get("camera").unwrap_or(b.node)).filter(|c| c.get("cameraRes").is_some()).or_else(|| props?.get("cameras")?.get("camera"));
    let pair = |tag: &str| camera.and_then(|c| c.get(tag)).map(|n| n.nums()).filter(|v| v.len() == 2 && v[0] > 0.0 && v[1] > 0.0);
    let res = pair("cameraRes").unwrap_or(vec![1920.0, 1080.0]);
    let unit = pair("cameraSize").map_or(120.0, |s| res[0] / s[0]);
    (p.width, p.height) = (res[0].clamp(1.0, 16384.0) as u32, res[1].clamp(1.0, 16384.0) as u32);
    let output = props.and_then(|p| p.get("outputs")).and_then(|o| o.nodes().find(|n| n.attr("name") == Some("main")));
    if let Some(f) = output.and_then(|o| o.num("fps")).filter(|f| *f > 0.0) { p.fps = f }
    if let Some([r, g, b, a]) = props.and_then(|p| p.get("bgColor")).map(|c| c.nums()).as_deref() { if *a > 0.0 { p.background = [*r as u8, *g as u8, *b as u8, 255] } }

    // Levels, then the columns that show them.
    let mut defs: Vec<Wanted> = vec![];
    let mut level_of: HashMap<&str, usize> = HashMap::new();
    if let Some(set) = tnz.get("levelSet") {
        set.walk(&mut |n| {
            let Some(id) = n.attr("id").filter(|_| n.get("path").is_some() && !level_of.contains_key(n.attr("id").unwrap_or(""))) else { return };
            let info = n.get("info");
            let dpi = info.filter(|i| i.attr("dpiType") != Some("image")).and_then(|i| i.attr("dpix")?.parse::<f32>().ok()).filter(|d| *d > 0.0);
            level_of.insert(id, defs.len());
            defs.push(Wanted { path: n.get("path").and_then(|p| p.words().first().copied()).unwrap_or(""), name: n.words().first().map_or("Level".into(), |w| w.to_string()), dpi, used: BTreeSet::new() });
        });
    }
    let list: Vec<&Node> = sheet.get("columns").into_iter().flat_map(|c| c.nodes()).collect();
    let mut cols: Vec<Col> = vec![];
    for (index, n) in list.iter().enumerate() {
        match n.tag.as_str() {
            "levelColumn" => { let (cells, stops) = cells(n, &level_of, end); if cells.iter().any(|c| c.is_some()) { cols.push(Col { index, node: n, cells, stops }) } }
            "folderColumn" | "pegbarColumn" => {}
            t => { notes.insert(match t { "soundColumn" => "Sounds are not imported: add them with File > Import media".into(), "soundTextColumn" => "Lip sync notes are not kept".into(), "paletteColumn" => "Palette columns are not kept".into(), "zeraryColumn" => "Effects that draw on their own (gradients, clouds…) are not kept".into(), "meshColumn" => "Plastic deformations are not kept".into(), t => format!("Not kept: {t}") }); }
        }
    }
    let mut subs = false;
    tnz.walk(&mut |n| subs |= n.tag == "childLevel");
    if subs { notes.insert("Sub-scenes are not imported".into()); }
    for c in &cols { for (l, f) in c.cells.iter().flatten() { defs[*l].used.insert(f.clone()); } }
    // Tahoma2D holds a drawing over the empty frames after it (implicit hold). Without that, as in
    // OpenToonz, the drawing is written on every frame that shows it. The file does not say which.
    let count = |f: fn(&[Option<(usize, Fid)>]) -> bool| cols.iter().map(|c| c.cells.windows(2).filter(|w| f(w)).count()).sum::<usize>();
    let held = tnz.get("generator").is_some_and(|g| g.words().iter().any(|w| w.contains("Tahoma")))
        && count(|w| w[0].is_some() && w[1].is_none()) >= count(|w| w[0].is_some() && w[0] == w[1]);
    let size: u64 = defs.iter().filter(|d| !d.used.is_empty() && d.path.to_lowercase().ends_with(".tlv")).filter_map(|d| {
        use std::io::Read;
        let (dir, file) = locate(path, d.path)?;
        let mut head = vec![];
        std::fs::File::open(dir.join(file)).ok()?.take(80).read_to_end(&mut head).ok()?;
        let at = 12 + if head.get(3..5)? >= &b"14"[..] { 40 } else { 0 };
        Some([0, 4, 8].iter().filter_map(|k| i32_at(&head, at + k)).map(|v| v.max(0) as u64).product::<u64>().saturating_mul(4))
    }).sum();
    let mut sources: Vec<Option<Source>> = defs.iter().map(|d| if d.used.is_empty() { None } else { load_level(path, d, size <= ROOM, &mut lines) }).collect();

    // Every level once, shared by the columns that show it.
    let mut made: HashMap<Vec<usize>, u32> = HashMap::new();
    let mut objs: HashMap<String, u32> = HashMap::new();
    let mut scales: Vec<(u32, String, f32)> = vec![];
    let mut layer_of: HashMap<usize, u32> = HashMap::new();
    for c in &cols {
        let mut used: Vec<usize> = c.cells.iter().flatten().map(|x| x.0).collect::<BTreeSet<_>>().into_iter().collect();
        used.retain(|l| sources[*l].is_some());
        let kinds: BTreeSet<bool> = used.iter().map(|l| sources[*l].as_ref().unwrap().kind == LevelKind::Toonz).collect();
        let kind = if kinds.len() == 1 && kinds.contains(&true) { LevelKind::Toonz } else { LevelKind::Raster };
        let i = p.add_column(kind);
        let (own, obj) = (p.columns[i].level, p.columns[i].obj);
        // Several levels in one column become one: their numbers and styles follow each other.
        let mut shift: HashMap<usize, u32> = HashMap::new();
        if let Some(l) = made.get(&used).filter(|_| used.len() == 1) {
            p.levels.remove(&own);
            p.columns[i].level = *l;
            shift.insert(used[0], 0);
        } else {
            let level = p.levels.get_mut(&own).unwrap();
            level.name = used.first().map_or("Level".into(), |l| defs[*l].name.clone());
            level.palette.clear();
            for l in &used {
                let s = sources[*l].as_mut().unwrap();
                let (n, styles) = (level.next_number() - 1, level.palette.len() as u32);
                shift.insert(*l, n);
                if level.frame.is_none() && s.size[0] > 0 && s.size != [p.width, p.height] { level.frame = Some(s.size) }
                for (k, d) in &s.drawings {
                    let d = match d {
                        Drawing::Toonz(c) if kind == LevelKind::Raster => Drawing::Raster(Arc::new(Raster::of(c.w, c.h, c.bytes(&s.palette)))),
                        Drawing::Toonz(c) if styles > 0 => {
                            let up = |v: u32| if v == 0 { 0 } else { (v + styles).min(0xfff) };
                            Drawing::Toonz(Arc::new(Cm { uid: new_uid(), w: c.w, h: c.h, px: c.px.map(|q| { let (i, f, t) = unpack(q); pack(up(i), up(f), t) }) }))
                        }
                        d => d.clone(),
                    };
                    level.drawings.insert(k + n, d);
                }
                level.palette.extend(&s.palette);
            }
            if level.palette.is_empty() { level.palette.push(INK) }
            made.insert(used.clone(), own);
        }
        let mut out: Vec<Option<u32>> = vec![];
        let mut missing = false;
        for (r, cell) in c.cells.iter().enumerate() {
            out.push(match cell {
                Some((l, f)) => match sources[*l].as_ref().and_then(|s| s.ids.get(f).filter(|n| s.drawings.contains_key(n))) { Some(n) => Some(n + shift[l]), None => { missing |= sources[*l].is_some(); Some(STOP) } },
                None if c.stops.contains(&r) || !held && (r == 0 || c.cells[r - 1].is_some()) => Some(STOP),
                None => None,
            });
        }
        if !held { out.push(Some(STOP)) }
        // A drawing written again on each frame is one exposure.
        let mut last = None;
        for c in &mut out { if c.is_some() { if *c == last { *c = None } else { last = *c } } }
        if missing { lines.push(format!("{}: some frames show drawings that the file does not have", used.first().map_or("Level", |l| &defs[*l].name))) }
        let status = c.node.num("status").unwrap_or(0.0) as i32;
        let col = &mut p.columns[i];
        (col.cells, col.visible, col.locked) = (out, status & 2 == 0, status & 8 != 0);
        let id = format!("Col{}", c.index + 1);
        let o = p.object_mut(obj).unwrap();
        o.name = bar(&id).and_then(|b| b.node.get("name")).and_then(|n| n.words().first().map(|w| w.to_string())).or(used.first().map(|l| defs[*l].name.clone())).unwrap_or(id.clone());
        let k = used.first().and_then(|l| sources[*l].as_ref()?.dpi).map_or(1.0, |d| unit / d);
        layer_of.insert(c.index, obj);
        // Drawings at another resolution than the camera: the movement goes to a peg, for the
        // layers linked to this one not to be scaled too.
        if (k - 1.0).abs() > 0.002 && bar(&id).is_some() { scales.push((obj, id, k)) } else { objs.insert(id, obj); }
        if let Some(op) = c.node.num("camerastand_opacity") { p.object_mut(obj).unwrap().channels[OPACITY].default = (op / 2.55).clamp(0.0, 100.0) }
    }
    drop(sources);

    // Pegs and cameras, and columns without drawings that others follow.
    if let Some(b) = main { objs.insert(b.id.clone(), p.camera); }
    for (obj, id, k) in &scales {
        let peg = p.add_object(format!("{} Peg", p.name_of(*obj)), ObjKind::Peg);
        let o = p.object_mut(*obj).unwrap();
        o.parent = Some(peg);
        (o.channels[SCALE_X].default, o.channels[SCALE_Y].default) = (k * 100.0, k * 100.0);
        objs.insert(id.clone(), peg);
    }
    for b in bars.iter().filter(|b| b.id != "Table") {
        if objs.contains_key(&b.id) { continue }
        let led = bars.iter().any(|c| c.parent == b.id);
        let kind = if b.id.starts_with("Camera") { ObjKind::Camera } else if b.id.starts_with("Peg") || led { ObjKind::Peg } else { continue };
        let name = b.node.get("name").and_then(|n| n.words().first().map(|w| w.to_string())).unwrap_or(b.id.clone());
        objs.insert(b.id.clone(), p.add_object(name, kind));
    }
    for b in &bars {
        let Some(id) = objs.get(&b.id).copied() else { continue };
        let up = objs.get(&b.parent).copied().filter(|u| p.can_parent(id, *u));
        let o = p.object_mut(id).unwrap();
        place(o, b, unit, &mut notes);
        o.parent = up;
    }
    if let Some(o) = main.and_then(|b| b.node.get("name")).and_then(|n| n.words().first().map(|w| w.to_string())) { let c = p.camera; p.object_mut(c).unwrap().name = o }

    // Folders, the inner ones first. A folder's column stands above what it holds.
    let ids = |n: &Node| n.get("folderIds").map(|f| f.nums().iter().map(|v| *v as i32).collect::<Vec<_>>()).unwrap_or_default();
    let mut folders: Vec<(usize, &Node)> = list.iter().copied().enumerate().filter(|(_, n)| n.tag == "folderColumn").collect();
    folders.sort_by_key(|(_, n)| std::cmp::Reverse(ids(n).len()));
    let mut group: HashMap<i32, u32> = HashMap::new();
    for (index, n) in folders.iter().copied() {
        let Some(id) = n.num("columnFolderId").map(|v| v as i32) else { continue };
        let inside: Vec<u32> = list.iter().enumerate().filter(|(_, c)| ids(c).last() == Some(&id)).filter_map(|(i, c)| match c.num("columnFolderId") { Some(f) => group.get(&(f as i32)).copied(), None => layer_of.get(&i).copied() }).collect();
        if inside.is_empty() { continue }
        let g = p.add_group(&inside, None);
        group.insert(id, g);
        let status = n.num("status").unwrap_or(0.0) as i32;
        if let Some(x) = p.group_mut(g) { (x.visible, x.locked, x.open) = (status & 2 == 0, status & 8 != 0, n.num("expanded") != Some(0.0)) }
        if let Some(name) = bar(&format!("Col{}", index + 1)).and_then(|b| b.node.get("name")).and_then(|n| n.words().first().map(|w| w.to_string())) { p.object_mut(g).unwrap().name = name }
    }

    // Blend modes and mattes.
    if let Some(net) = sheet.get("fxnodes") {
        let mut fx = Fx { defs: HashMap::new(), columns: HashMap::new(), notes: &mut notes };
        for (i, c) in list.iter().enumerate() { if let Some(id) = c.get("fx").and_then(|f| f.nodes().next()?.attr("id")) { fx.columns.insert(id, i); } }
        net.walk(&mut |n| if let (Some(id), Some(_)) = (n.attr("id"), n.get("ports")) { fx.defs.insert(id, n); });
        let mut todo: Vec<&str> = net.get("terminal").into_iter().flat_map(|t| t.nodes()).flat_map(|f| f.nodes()).filter_map(|f| f.attr("id")).collect();
        // Plain columns first: one that is both shown and matted keeps its plain picture.
        todo.sort_by_key(|id| !fx.columns.contains_key(id));
        let all = todo.is_empty();
        let mut shown: HashMap<usize, Way> = HashMap::new();
        let mut i = 0;
        while i < todo.len() && i < 10_000 {
            let w = fx.follow(todo[i], 0);
            for b in &w.below { if let Some((k, _)) = fx.defs.get_key_value(b.as_str()).map(|x| (*x.0, ())).or(fx.columns.get_key_value(b.as_str()).map(|x| (*x.0, ()))) { if !todo.contains(&k) { todo.push(k) } } }
            if let Some(c) = w.column { if shown.insert(c, w).is_some() { fx.notes.insert("A column used by several effects keeps the last one only".into()); } }
            i += 1;
        }
        for c in &cols {
            let Some(obj) = layer_of.get(&c.index).copied() else { continue };
            let Some(w) = shown.get(&c.index) else {
                // Not connected to the picture: a matte for others, or nothing at all.
                if !all { if let Some(l) = p.graph.chain(obj).and_then(|c| c.end) { p.graph.unlink(|x| *x == l) } }
                continue;
            };
            for (m, out) in &w.masks {
                let Some(from) = layer_of.get(m).and_then(|o| p.graph.chain(*o)).map(|c| c.layer) else { continue };
                let Some(n) = p.graph.add_fx(obj, Kind::SetAlpha) else { continue };
                if *out {
                    let at = p.graph.node(n).map_or([0.0; 2], |n| [n.pos[0], n.pos[1] + 140.0]);
                    let v = p.graph.add(Kind::MaskInvert, at);
                    p.graph.connect(from, 1, v, 0);
                    p.graph.connect(v, 0, n, 1);
                } else { p.graph.connect(from, 1, n, 1); }
            }
            if w.blend != 0 { p.graph.set_blend(obj, w.blend) }
        }
    }
    if p.columns.is_empty() { p.add_column(LevelKind::Toonz); }
    if end > 0 && p.len() != end { p.range = Some((0, end - 1)) }
    lines.extend(notes);
    Ok((p, lines))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine;
    // Levels written with the LZO library itself. A: 40 x 30 at 60 dpi, drawings 1 (a box of
    // 20 x 12 at 4, 2 from the bottom left, its lowest row in ink), 2 and 3b (empty). B: the newer
    // format, at 120 dpi.
    const A: &str = "VExWMTRCMWFUZXN0AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACgAAAAeAAAAAwAAAFYBAABWAQAATFpPIAQAAAACAAAAFAAAAAwAAABAAAAAAAAAAAAATkAAAAAAAABOQBQAAAAMAAAAAgAAAAUAABAAAAAQACAnHAAB/wIAACAAAP4MAAEAAAD/IBsMAAwAAAD/AAAA/wAAAP8AAAARAAAAAAAAAAAAACgAAAAeAAAATwAAAAAAAAAAAE5AAAAAAAAATkAoAAAAHgAAAAIAAAAFAAAQAAAAEAAgdxwAAf8DAAAgAAAAAAAAAAAAAAAAAAAAAABtDAABAAAA/yBrDAAMAAAA/wAAAP8AAAD/AAAAEQAAAAAAAAAAAAAAAAAAAAAAAA8AAAAAAAAAAABOQAAAAAAAAE5AAAAAAAAAAAACAAAAEQAAAQAAAABMAAAAZAAAAAIAAAAAsAAAAHMAAAADAAAAYiMBAAAzAAAA";
    const B: &str = "VExWMTVCMWFUZXN0AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACgAAAAeAAAAAgAAABABAAAQAQAATFpPIAQAAAACAAAAFAAAAAwAAABAAAAAAAAAAAAAXkAAAAAAAABeQBQAAAAMAAAAAgAAAAUAABAAAAAQACAnHAAB/wIAACAAAP4MAAEAAAD/IBsMAAwAAAD/AAAA/wAAAP8AAAARAAAKAAAACgAAAAgAAAAIAAAAPAAAAAAAAAAAAF5AAAAAAAAAXkAIAAAACAAAAAIAAAAFAAAgAAAAIAA2HAAB/wEAACCcDAABAAAA/yoMAAwAAAD/AAAA/wAAAP8AAAARAAABAAAAAAAAAEwAAABkAAAABAAAAAAAAACwAAAAYAAAAA==";
    fn bytes(s: &str) -> Vec<u8> { base64::engine::general_purpose::STANDARD.decode(s).unwrap() }
    const PALETTE: &str = r#"<palette name="1"> <version> 71 0 </version> <styles> <style> color_0 3 255 255 255 0 </style>
        <style> "|-1-1"color_1 3 10 20 30 255 </style> <style> "|-1" "@old name" "my red" 3 200 0 0 255 </style> <style> _1 paper 4001 "a.myb" 90 80 70 255 0 1 </style> </styles> </palette>"#;

    /// A project folder: the scene in `scenes/`, levels A and B in `drawings/`.
    pub(crate) fn project(name: &str, scene: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aninim-toonz-{name}-{}", std::process::id()));
        for s in ["scenes/sub", "drawings"] { std::fs::create_dir_all(d.join(s)).unwrap() }
        std::fs::write(d.join("drawings/A.tlv"), bytes(A)).unwrap();
        std::fs::write(d.join("drawings/A.tpl"), PALETTE).unwrap();
        std::fs::write(d.join("drawings/B.tlv"), bytes(B)).unwrap();
        let f = d.join("scenes/sub/My scene.tnz");
        std::fs::write(&f, scene).unwrap();
        f
    }
    pub(crate) fn scene(columns: &str, bars: &str, fx: &str) -> String {
        format!(r#"<tnz framecount="12" version="71.1"> <generator> "Tahoma2D 1.5.2" </generator>
        <properties> <outputs> <output name="main"> <fps> 12 </fps> </output> </outputs> </properties>
        <levelSet> <levels> <level id='1'> A <info dpiType="image"/> <path> "+drawings\\A.tlv" </path> </level>
        <level id='2'> B <info dpiType="image"/> <path> "+drawings\\B.tlv" </path> </level> </levels>
        <folder name="Cast"> <levels> <level id='1'/> </levels> </folder> </levelSet>
        <xsheet> <columns> {columns} </columns> <pegbars>
        <pegbar activeboth="yes" id="Camera1"> <parent handle="B" id="None" parentHandle="B"> </parent> <camera> <cameraSize> 1 0.5 </cameraSize> <cameraRes> 120 60 </cameraRes> </camera> </pegbar>
        {bars} </pegbars> <fxnodes> {fx} </fxnodes> </xsheet> </tnz>"#)
    }
    pub(crate) fn column(id: u32, cells: &str) -> String { format!("<levelColumn id='{id}'> <status> 0 </status> <cells> {cells} </cells> <fx> <Toonz_columnFx id='{}'> <params> </params> <ports> </ports> </Toonz_columnFx> </fx> </levelColumn>", id + 1) }

    #[test]
    fn levels_open_as_they_were_drawn() {
        let t = Tlv::open(bytes(A)).unwrap();
        assert_eq!((t.w, t.h, t.dpi()), (40, 30, Some(60.0)));
        assert_eq!(t.frames.iter().map(|f| f.0.clone()).collect::<Vec<_>>(), [(1, "".into()), (2, "".into()), (3, "b".into())]);
        let c = t.drawing(t.frames[0].1).unwrap();
        let at = |x: usize, y: usize| unpack(c.px[y * 40 + x]);
        // Rows count from the bottom in the file: the first one of the box is the 28th from the top.
        assert_eq!((at(4, 27), at(23, 27), at(4, 26), at(24, 27), at(4, 28), at(3, 27)), ((1, 0, 0), (1, 0, 0), (0, 2, 255), (0, 0, 255), (0, 0, 255), (0, 0, 255)));
        assert!(t.drawing(t.frames[2].1).unwrap().px.full().iter().all(|p| *p == EMPTY));
        let t = Tlv::open(bytes(B)).unwrap();
        assert_eq!((t.frames.len(), t.dpi()), (2, Some(120.0)));
        assert!(t.frames.iter().all(|f| t.drawing(f.1).is_some()));
        assert_eq!(palette(&parse(PALETTE).unwrap()).unwrap(), (vec![[10, 20, 30, 255], [200, 0, 0, 255], [90, 80, 70, 255]], true));
    }
    #[test]
    fn damaged_levels_are_refused() {
        for s in [A, B] {
            let good = bytes(s);
            for n in 0..good.len() { if let Ok(t) = Tlv::open(good[..n].to_vec()) { for f in &t.frames { let _ = t.drawing(f.1); } } }
            for n in 48..good.len() { for v in [0, 1, 17, 0x7f, 0xff] { let mut d = good.clone(); d[n] = v; if let Ok(t) = Tlv::open(d) { for f in t.frames.iter().take(8) { if (t.w as u64 * t.h as u64) < 1 << 20 { let _ = t.drawing(f.1); } } } } }
        }
        assert!(parse("<a><b").is_err() && parse("</a>").is_err() && parse("<a b='1").is_err());
        assert!(load(Path::new("nowhere.tnz")).is_err());
    }
    #[test]
    fn a_scene_opens_with_its_timing_and_movement() {
        // Column 1 holds its drawings; column 2 runs through both of B's, then loops them.
        let cols = column(10, "<cell> 0 1 <level id='1'/>0001 0 </cell> <cell> 4 1 <level id='1'/>0003b 0 </cell> <cell> 6 1 <level id='1'/>0002 0 </cell> <cell> 8 1 <level id='1'/>x 0 </cell>")
            + &column(20, "<cell> 0 2 <level id='2'/>0001 3 </cell>").replace("</levelColumn>", "<loops> 0 1 </loops> <folderIds> 1 </folderIds> </levelColumn>")
            + "<folderColumn id='30'> <status> 3 </status> <columnFolderId> 1 </columnFolderId> <expanded> 0 </expanded> </folderColumn>";
        let bars = r#"<pegbar id="Table"> </pegbar>
            <pegbar id="Col1"> <parent handle="B" id="Table" parentHandle="B"> </parent> <name> "the box" </name> <center> 0.1 0.2 -0.1 -0.2 </center>
              <x> <default> 0 </default> <keyframes> <S> 0 0 2 0 </S> <L> <prev> 0.5 -2 0 </prev> 8 0.5 </L> </keyframes> </x>
              <y> <default> 0.1 </default> </y> <rot> <default> 90 </default> </rot> <sc> <default> 2 </default> </sc> <sx> <default> 1 </default> <keyframes> <L step="2"> 0 1 </L> <C> <prev> 2 </prev> 4 2 </C> <L> <prev> 3 </prev> 6 3 </L> </keyframes> </sx> </pegbar>
            <pegbar id="Col2"> <parent handle="B" id="Col1" parentHandle="C"> </parent> </pegbar> <pegbar id="Col3"> <name> Folder1 </name> </pegbar>"#;
        let f = project("timing", &scene(&cols, bars, ""));
        let (p, notes) = load(&f).unwrap();
        assert_eq!((p.width, p.height, p.fps, p.name.as_str(), p.len()), (120, 60, 12.0, "My scene", 12));
        assert_eq!((0..9).map(|f| p.columns[0].cell(f)).collect::<Vec<_>>(), [Some(1), Some(1), Some(1), Some(1), Some(4), Some(4), Some(2), Some(2), None], "3b has a number of its own");
        assert_eq!((0..12).map(|f| p.columns[1].cell(f).unwrap()).collect::<Vec<_>>(), [1, 4, 1, 4, 1, 4, 1, 4, 1, 4, 1, 4]);
        // 120 pixels an inch, and Y downwards. The drawings are at 60: twice as large, on a peg.
        let box1 = p.columns[0].obj;
        assert_eq!(p.name_of(box1), "the box");
        let peg = p.object(p.object(box1).unwrap().parent.unwrap()).unwrap();
        let v = |i: usize, f: f32| (peg.channels[i].eval(f) * 100.0).round() / 100.0;
        assert_eq!((v(POS_X, 0.0), v(POS_X, 4.0), v(POS_X, 8.0), v(POS_Y, 0.0), v(ROT, 0.0), v(CENTER_X, 0.0), v(CENTER_Y, 0.0)), (0.0, 30.0, 60.0, -12.0, -90.0, 12.0, -24.0));
        assert_eq!((v(SCALE_X, 0.0), v(SCALE_X, 1.0), v(SCALE_X, 2.0), v(SCALE_X, 5.0), v(SCALE_X, 6.0), v(SCALE_Y, 3.0)), (200.0, 200.0, 300.0, 400.0, 600.0, 200.0));
        assert_eq!(p.object(box1).unwrap().channels[SCALE_X].default, 200.0);
        let second = p.object(p.columns[1].obj).unwrap();
        assert_eq!((second.parent, second.channels[POS_X].default), (Some(peg.id), 960.0), "8 inches along the parent");
        assert!(!p.shown(1) && p.shown(0) && p.groups.len() == 1 && p.name_of(p.groups[0].obj) == "Folder1" && !p.groups[0].open);
        assert!(notes.iter().any(|n| n.contains("B: palette not found")) && notes.iter().any(|n| n.contains("textured styles")) && notes.len() == 2, "{notes:?}");
        std::fs::remove_dir_all(f.ancestors().nth(3).unwrap()).unwrap();
    }
    #[test]
    fn mattes_and_blend_modes_follow() {
        // A white-less scene: B multiplied, kept inside A, which is a matte only.
        let cols = column(10, "<cell> 0 1 <level id='1'/>0001 0 </cell>") + &column(20, "<cell> 0 1 <level id='2'/>0001 0 </cell>");
        let fx = |tag: &str| format!("<internal> <fxnode> <multFx id='40'> <ports> <Source1> <{tag} id='41'> <ports> <Source> <Toonz_columnFx id='21'/> </Source> <Matte> <Toonz_columnFx id='11'/> </Matte> </ports> </{tag}> </Source1> <Source2> </Source2> </ports> </multFx> </fxnode> </internal> <terminal> <fxnode> <multFx id='40'/> </fxnode> </terminal>");
        let bars = r#"<pegbar id="Col1"> </pegbar> <pegbar id="Col2"> </pegbar>"#;
        let mut seen = vec![];
        for tag in ["inFx", "outFx", "blurFx"] {
            let f = project(tag, &scene(&cols, bars, &fx(tag)));
            let (p, notes) = load(&f).unwrap();
            assert_eq!(p.graph.blend_of(p.columns[1].obj), Some(1));
            assert_eq!(notes.iter().any(|n| n == "Effect not kept: blur"), tag == "blurFx");
            let r = crate::render::render_frame(&p, 0, 1.0, false);
            seen.push(r.pixels().iter().filter(|c| c.alpha() > 127).count());
            std::fs::remove_dir_all(f.ancestors().nth(3).unwrap()).unwrap();
        }
        assert!(seen[2] > 200 && seen[0] > 0 && seen[1] > 0 && seen[0] + seen[1] == seen[2], "inside, outside, all: {seen:?}");
    }
    #[test]
    fn eases_stay_close_to_the_original() {
        // Toonz: two arcs and a straight part between them.
        let ease = |e0: f32, e1: f32, x: f32| { let d = 20.0; let v = 2.0 / (d + d - e1 - e0); if x < e0 { 0.5 * v / e0 * x * x } else if x > d - e1 { 1.0 - 0.5 * v / e1 * (d - x) * (d - x) } else { x * v - 0.5 * v * e0 } };
        for (a, b) in [(10.0, 10.0), (4.0, 6.0), (0.0, 8.0), (3.0, 0.0), (14.0, 0.0), (20.0, 0.0), (0.0, 0.0)] {
            let n = parse(&format!("<x> <default> 0 </default> <keyframes> <E> 0 0 {a} </E> <L> <prev> 1 -{b} </prev> 20 1 </L> </keyframes> </x>")).unwrap();
            let mut c = Channel::new("x", [0; 3], 0.0, -9.0, 9.0);
            Param::read(n.get("x"), 0.0, &mut BTreeSet::new()).fill(&mut c);
            for x in 0..=20 { let (u, w) = (c.eval(x as f32), ease(a, b, x as f32)); assert!((u - w).abs() < 0.04, "{a} {b} at {x}: {u} for {w}") }
        }
    }
    /// `ANINIM_TNZ=scene.tnz cargo test open_toonz_scene -- --ignored --nocapture`: opens a real
    /// scene and writes a few of its frames beside it.
    #[test]
    #[ignore]
    fn open_toonz_scene() {
        let f = PathBuf::from(std::env::var("ANINIM_TNZ").expect("ANINIM_TNZ: the scene"));
        let t = std::time::Instant::now();
        let (p, notes) = load(&f).unwrap();
        println!("{} x {}, {} frames, {} layers, {} drawings, {:?}\n{}", p.width, p.height, p.len(), p.columns.len(), p.levels.values().map(|l| l.drawings.len()).sum::<usize>(), t.elapsed(), notes.join("\n"));
        for n in [0, p.len() / 2, p.len() - 1] { crate::render::render_frame(&p, n, 960.0 / p.width as f32, true).save_png(f.with_extension(format!("{n}.png"))).unwrap() }
    }
}
