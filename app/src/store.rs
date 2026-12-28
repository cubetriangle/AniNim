//! How a scene file keeps its drawings: each one, already compressed, in a file of its own inside
//! the zip, named by the scene. Compressed bytes stay with the drawing they were made from (or
//! read from), so saving again only compresses the drawings changed since.
//!
//! Outside a scene file, and in scenes from before 0.2.9, a drawing is written in place.
use crate::model::{new_uid, Drawing, Project, Raster, VStroke, Vector};
use crate::raster_tools::Cm;
use crate::sheet::{Area, Sheet};
use base64::Engine;
use serde::{de::DeserializeOwned, de::Error as _, ser::Error as _, Deserialize, Deserializer, Serialize, Serializer};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::sync::{Arc, OnceLock};

type Res<T> = Result<T, String>;
type Bytes = Arc<Vec<u8>>;
fn err(e: impl std::fmt::Display) -> String { e.to_string() }

/// Where drawings are in the zip.
pub const DIR: &str = "drawings/";

thread_local! {
    /// Filled while a scene is being written on this thread.
    static OUT: RefCell<Option<BTreeMap<String, Bytes>>> = const { RefCell::new(None) };
    /// The drawings of the scene being read on this thread.
    static IN: RefCell<HashMap<String, Loaded>> = RefCell::new(HashMap::new());
}
enum Loaded { Raster(Vec<u8>, Bytes), Toonz(Vec<u32>, Bytes), Vector(Vec<VStroke>, Bytes) }

// ---------------------------------------------------------------- compressing

fn deflate(d: &[u8]) -> Res<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    z.write_all(d).map_err(err)?;
    z.finish().map_err(err)
}
fn inflate(d: &[u8], most: u64) -> Res<Vec<u8>> {
    let mut v = vec![];
    flate2::read::ZlibDecoder::new(d).take(most).read_to_end(&mut v).map_err(err)?;
    Ok(v)
}
fn dots(raw: &[u8]) -> Vec<u32> { raw.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect() }

impl Raster {
    fn packed(&self) -> Res<Bytes> { self.px.packed(|_| match self.pixmap() { Some((_, _, pm)) => pm.encode_png().map_err(err), None => Ok(vec![]) }) }
}
impl Cm {
    fn packed(&self) -> Res<Bytes> { self.px.packed(|s| if s.stored().is_empty() { Ok(vec![]) } else { deflate(&s.stored().iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>()) }) }
}
impl Vector {
    fn packed(&self) -> Res<Bytes> {
        if let Some(b) = self.packed.get() { return Ok(b.clone()) }
        let b = deflate(&serde_json::to_vec(&self.strokes).map_err(err)?)?;
        Ok(self.packed.get_or_init(|| Arc::new(b)).clone())
    }
}
fn pack(d: &Drawing) -> Res<Bytes> { match d { Drawing::Raster(r) => r.packed(), Drawing::Toonz(c) => c.packed(), Drawing::Vector(v) => v.packed() } }

// ---------------------------------------------------------------- whole scenes

/// The scene as text, and the files it names.
pub fn write(p: &Project) -> Res<(Vec<u8>, BTreeMap<String, Bytes>)> {
    use rayon::prelude::*;
    // A drawing that cannot be compressed stops the save here, before anything is written.
    p.levels.values().flat_map(|l| l.drawings.values()).collect::<Vec<_>>().par_iter().try_for_each(|d| pack(d).map(|_| ()))?;
    OUT.set(Some(BTreeMap::new()));
    let text = serde_json::to_vec(p);
    let files = OUT.take().unwrap_or_default();
    Ok((text.map_err(err)?, files))
}
/// A scene from its text and the files found with it.
pub fn read<T: DeserializeOwned>(text: &[u8], files: Vec<(String, Vec<u8>)>) -> Res<T> {
    use rayon::prelude::*;
    let open = |(name, b): (String, Vec<u8>)| -> Res<(String, Loaded)> {
        let b = Arc::new(b);
        let bad = |e: String| format!("{name}: {e}");
        let l = match name.rsplit('.').next() {
            Some("png") => Loaded::Raster(tiny_skia::Pixmap::decode_png(&b).map_err(err).map_err(bad)?.take(), b),
            Some("cm") => Loaded::Toonz(dots(&inflate(&b, 1 << 32).map_err(bad)?), b),
            Some("strokes") => Loaded::Vector(serde_json::from_slice(&inflate(&b, 1 << 32).map_err(bad)?).map_err(err).map_err(bad)?, b),
            _ => return Err(bad("unknown kind of drawing".into())),
        };
        Ok((name, l))
    };
    let all: HashMap<_, _> = files.into_par_iter().map(open).collect::<Res<_>>()?;
    IN.set(all);
    let p = serde_json::from_slice(text).map_err(err);
    IN.take();
    p
}

// ---------------------------------------------------------------- one drawing

/// Every way a drawing was ever written; what is absent is left out.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Entry {
    #[serde(skip_serializing_if = "Option::is_none")]
    w: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    h: Option<u32>,
    /// The part of the canvas that is stored; none: all of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    area: Option<Area>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    png: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    strokes: Option<Vec<VStroke>>,
}
/// Name of the file `b` goes to when a scene is being written.
fn put(uid: u64, ext: &str, b: &Bytes) -> Option<String> {
    OUT.with_borrow_mut(|o| o.as_mut().map(|m| { let n = format!("{DIR}{uid}.{ext}"); m.insert(n.clone(), b.clone()); n }))
}
fn text(b: &[u8]) -> String { base64::engine::general_purpose::STANDARD.encode(b) }
fn bytes(t: &str) -> Res<Vec<u8>> { base64::engine::general_purpose::STANDARD.decode(t).map_err(err) }
fn got(file: &str) -> Res<Loaded> { IN.with_borrow_mut(|m| m.remove(file)).ok_or_else(|| format!("{file} is missing")) }
const MIXED: &str = "a drawing of another kind";
const SIZE: &str = "bad drawing size";

impl Serialize for Raster {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let b = self.packed().map_err(S::Error::custom)?;
        let e = Entry { w: Some(self.w), h: Some(self.h), area: Some(self.px.area()), ..Default::default() };
        if b.is_empty() { return e.serialize(s) }
        match put(self.uid, "png", &b) { Some(f) => Entry { file: Some(f), ..e }, None => Entry { png: Some(text(&b)), ..e } }.serialize(s)
    }
}
impl TryFrom<Entry> for Raster {
    type Error = String;
    fn try_from(e: Entry) -> Res<Self> {
        let (w, h) = (e.w.ok_or(SIZE)?, e.h.ok_or(SIZE)?);
        let (px, kept) = match (&e.file, &e.png) {
            (Some(f), _) => match got(f)? { Loaded::Raster(px, b) => (px, Some(b)), _ => return Err(MIXED.into()) },
            (None, Some(t)) => {
                let pm = tiny_skia::Pixmap::decode_png(&bytes(t)?).map_err(err)?;
                // From before: the whole canvas, whose size is the picture's.
                if e.area.is_none() { return Ok(Raster::of(pm.width(), pm.height(), pm.take())) }
                (pm.take(), None)
            }
            _ => (vec![], None),
        };
        Ok(Raster { uid: new_uid(), w, h, px: Sheet::part(w, h, e.area.unwrap_or([0, 0, w, h]), px, kept).ok_or(SIZE)? })
    }
}
impl Serialize for Cm {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let b = self.packed().map_err(S::Error::custom)?;
        let e = Entry { w: Some(self.w), h: Some(self.h), area: Some(self.px.area()), ..Default::default() };
        if b.is_empty() { return e.serialize(s) }
        match put(self.uid, "cm", &b) { Some(f) => Entry { file: Some(f), ..e }, None => Entry { data: Some(text(&b)), ..e } }.serialize(s)
    }
}
impl TryFrom<Entry> for Cm {
    type Error = String;
    fn try_from(e: Entry) -> Res<Self> {
        let (w, h) = (e.w.ok_or(SIZE)?, e.h.ok_or(SIZE)?);
        let area = e.area.unwrap_or([0, 0, w, h]);
        let (px, kept) = match (&e.file, &e.data) {
            (Some(f), _) => match got(f)? { Loaded::Toonz(px, b) => (px, Some(b)), _ => return Err(MIXED.into()) },
            (None, Some(t)) => (dots(&inflate(&bytes(t)?, area[2] as u64 * area[3] as u64 * 4 + 4)?), None),
            _ => (vec![], None),
        };
        let mut px = Sheet::part(w, h, area, px, kept).ok_or(SIZE)?;
        if e.area.is_none() { px = Sheet::new(w, h, px.full().into_owned()) }
        Ok(Cm { uid: new_uid(), w, h, px })
    }
}
impl Serialize for Vector {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if OUT.with_borrow(|o| o.is_some()) {
            let b = self.packed().map_err(S::Error::custom)?;
            return Entry { file: put(self.uid, "strokes", &b), ..Default::default() }.serialize(s);
        }
        Entry { strokes: Some(self.strokes.clone()), ..Default::default() }.serialize(s)
    }
}
impl TryFrom<Entry> for Vector {
    type Error = String;
    fn try_from(e: Entry) -> Res<Self> {
        let Some(f) = &e.file else { return Ok(Vector::of(e.strokes.ok_or("a drawing without strokes")?)) };
        match got(f)? { Loaded::Vector(strokes, b) => Ok(Vector { uid: new_uid(), strokes, packed: OnceLock::from(b) }), _ => Err(MIXED.into()) }
    }
}
macro_rules! from_entry { ($($t:ty),*) => { $(impl<'de> Deserialize<'de> for $t {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> { Entry::deserialize(d)?.try_into().map_err(D::Error::custom) }
})* } }
from_entry!(Raster, Cm, Vector);
