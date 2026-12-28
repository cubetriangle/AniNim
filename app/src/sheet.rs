//! The pixels of a drawing. A drawing is mostly empty canvas: only the rectangle that holds
//! something is kept in memory, and the bytes a scene file stores are kept with it, so saving
//! compresses again only what was drawn on since.
use std::borrow::Cow;
use std::ops::{Index, IndexMut};
use std::sync::{Arc, OnceLock};

/// What a sheet is made of: bytes (premultiplied RGBA, 4 to a pixel) or colour-map entries.
pub trait Dot: Copy + PartialEq + Send + Sync + 'static {
    const PER: usize;
    fn blank() -> &'static Self;
}
impl Dot for u8 { const PER: usize = 4; fn blank() -> &'static u8 { &0 } }
impl Dot for u32 { const PER: usize = 1; fn blank() -> &'static u32 { &crate::raster_tools::EMPTY } }

/// A rectangle of pixels: x, y, width, height.
pub type Area = [u32; 4];
/// Empty pixels kept round the drawn ones: what is blended across the edge of the rectangle
/// comes out as it would on the whole canvas.
const RIM: usize = 2;
const NONE: Area = [0; 4];

/// A `w` × `h` canvas. Indices are those of the whole canvas, row after row, whatever is stored.
/// Writing brings the whole canvas back; `trim` lets go of the empty part again.
#[derive(Clone)]
pub struct Sheet<T> {
    w: u32,
    h: u32,
    area: Area,
    data: Vec<T>,
    /// Written to since the last `trim`.
    loose: bool,
    /// `data` as a scene file stores it. Any write clears it.
    packed: OnceLock<Arc<Vec<u8>>>,
}

/// The rectangle of a canvas, `w` pixels wide, that is not blank.
fn drawn<T: Dot>(px: &[T], w: usize) -> Option<[usize; 4]> {
    let row = w * T::PER;
    if row == 0 { return None }
    let blank = |s: &[T]| s.chunks(64).all(|c| c.iter().fold(true, |a, p| a & (*p == *T::blank())));
    let y0 = px.chunks_exact(row).position(|r| !blank(r))?;
    let y1 = px.chunks_exact(row).rposition(|r| !blank(r))?;
    let (mut x0, mut x1) = (w, 0);
    for r in px[y0 * row..(y1 + 1) * row].chunks_exact(row) {
        // Only what lies outside the columns known so far is looked at.
        if let Some(i) = r[..x0 * T::PER].iter().position(|p| *p != *T::blank()) { x0 = i / T::PER }
        if let Some(i) = r[x1 * T::PER..].iter().rposition(|p| *p != *T::blank()) { x1 += i / T::PER + 1 }
    }
    Some([x0, y0, x1, y1 + 1])
}

impl<T: Dot> Sheet<T> {
    pub fn blank(w: u32, h: u32) -> Self { Sheet { w, h, area: NONE, data: vec![], loose: false, packed: OnceLock::new() } }
    /// From the pixels of the whole canvas.
    pub fn new(w: u32, h: u32, px: Vec<T>) -> Self {
        assert_eq!(px.len(), w as usize * h as usize * T::PER, "canvas size");
        let mut s = Sheet { w, h, area: [0, 0, w, h], data: px, loose: true, packed: OnceLock::new() };
        s.trim();
        s
    }
    /// From the pixels of one rectangle and, when they come from a file, the bytes they were
    /// stored as. None when the sizes do not agree.
    pub fn part(w: u32, h: u32, area: Area, px: Vec<T>, packed: Option<Arc<Vec<u8>>>) -> Option<Self> {
        let [x, y, aw, ah] = area;
        if x.checked_add(aw)? > w || y.checked_add(ah)? > h || (aw as usize).checked_mul(ah as usize)?.checked_mul(T::PER)? != px.len() { return None }
        if px.is_empty() { return Some(Self::blank(w, h)) }
        let kept = OnceLock::new();
        if let Some(b) = packed { let _ = kept.set(b); }
        Some(Sheet { w, h, area, data: px, loose: false, packed: kept })
    }
    /// Length of the whole canvas.
    pub fn len(&self) -> usize { self.w as usize * self.h as usize * T::PER }
    fn whole(&self) -> bool { self.data.len() == self.len() }
    pub fn area(&self) -> Area { self.area }
    pub fn loose(&self) -> bool { self.loose }
    /// The pixels of `area`.
    pub fn stored(&self) -> &[T] { &self.data }
    /// Memory taken, in bytes.
    pub fn bytes(&self) -> usize { self.data.capacity() * std::mem::size_of::<T>() + self.packed.get().map_or(0, |p| p.capacity()) }
    /// Rows of `area`, each with the index its first pixel has on the whole canvas.
    pub fn rows(&self) -> impl Iterator<Item = (usize, &[T])> {
        let [x, y, w, _] = self.area.map(|v| v as usize);
        let cw = self.w as usize;
        self.data.chunks_exact((w * T::PER).max(1)).enumerate().map(move |(i, r)| (((y + i) * cw + x) * T::PER, r))
    }
    /// The whole canvas.
    pub fn full(&self) -> Cow<'_, [T]> {
        if self.whole() { return Cow::Borrowed(&self.data) }
        let mut v = vec![*T::blank(); self.len()];
        for (i, r) in self.rows() { v[i..i + r.len()].copy_from_slice(r) }
        Cow::Owned(v)
    }
    /// Every pixel through `f`, which leaves the blank one as it is.
    pub fn map(&self, f: impl Fn(T) -> T) -> Self {
        Sheet { w: self.w, h: self.h, area: self.area, data: self.data.iter().map(|p| f(*p)).collect(), loose: self.loose, packed: OnceLock::new() }
    }
    /// The whole canvas, to write on.
    pub fn edit(&mut self) -> &mut [T] {
        self.packed.take();
        if !self.whole() {
            self.data = self.full().into_owned();
            self.area = [0, 0, self.w, self.h];
        }
        self.loose = true;
        &mut self.data
    }
    /// Keep the drawn rectangle only.
    pub fn trim(&mut self) {
        if !std::mem::take(&mut self.loose) { return }
        // `loose` always comes with the whole canvas.
        let (w, h) = (self.w as usize, self.h as usize);
        let Some([x0, y0, x1, y1]) = drawn(&self.data, w) else { *self = Self::blank(self.w, self.h); return };
        let (x0, y0, x1, y1) = (x0.saturating_sub(RIM), y0.saturating_sub(RIM), (x1 + RIM).min(w), (y1 + RIM).min(h));
        if (x1 - x0, y1 - y0) == (w, h) { return }
        let mut v = Vec::with_capacity((x1 - x0) * (y1 - y0) * T::PER);
        for y in y0..y1 { v.extend_from_slice(&self.data[(y * w + x0) * T::PER..(y * w + x1) * T::PER]) }
        self.data = v;
        self.area = [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32];
        self.packed.take();
    }
    /// The bytes of `area` in a scene file, made by `f` the first time.
    pub fn packed(&self, f: impl FnOnce(&Self) -> Result<Vec<u8>, String>) -> Result<Arc<Vec<u8>>, String> {
        if let Some(b) = self.packed.get() { return Ok(b.clone()) }
        let mut b = f(self)?;
        b.shrink_to_fit();
        Ok(self.packed.get_or_init(|| Arc::new(b)).clone())
    }
    fn spot(&self, i: usize) -> Option<usize> {
        let (p, k) = (i / T::PER, i % T::PER);
        let (x, y) = (p % self.w as usize, p / self.w as usize);
        let [ax, ay, aw, ah] = self.area.map(|v| v as usize);
        (x >= ax && x < ax + aw && y >= ay && y < ay + ah).then(|| ((y - ay) * aw + x - ax) * T::PER + k)
    }
}
/// Same picture, however it is stored.
impl<T: Dot> PartialEq for Sheet<T> {
    fn eq(&self, o: &Self) -> bool {
        if (self.w, self.h) != (o.w, o.h) { return false }
        if self.area == o.area { return self.data == o.data }
        self.full() == o.full()
    }
}
impl<T: Dot> std::fmt::Debug for Sheet<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}×{} sheet, {:?} drawn", self.w, self.h, self.area) }
}
impl<T: Dot> Index<usize> for Sheet<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        if self.whole() { return &self.data[i] }
        assert!(i < self.len(), "pixel outside the canvas");
        self.spot(i).map_or(T::blank(), |i| &self.data[i])
    }
}
impl<T: Dot> IndexMut<usize> for Sheet<T> {
    fn index_mut(&mut self, i: usize) -> &mut T {
        if self.loose && self.packed.get().is_none() { return &mut self.data[i] }
        &mut self.edit()[i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dot(w: u32, h: u32, at: &[(u32, u32)]) -> Vec<u8> {
        let mut v = vec![0; (w * h * 4) as usize];
        for (x, y) in at { let i = ((y * w + x) * 4) as usize; v[i..i + 4].copy_from_slice(&[1, 2, 3, 4]) }
        v
    }
    #[test]
    fn keeps_the_drawn_part_and_gives_back_the_whole() {
        for at in [vec![], vec![(0, 0)], vec![(29, 19)], vec![(10, 9), (17, 12)], vec![(0, 5), (29, 5)], vec![(0, 0), (29, 19)]] {
            let px = dot(30, 20, &at);
            let s = Sheet::new(30, 20, px.clone());
            assert_eq!(s.full(), px, "{at:?}");
            assert!((0..px.len()).all(|i| s[i] == px[i]), "{at:?}");
            assert_eq!(s.len(), px.len());
        }
        let mut s = Sheet::new(30, 20, dot(30, 20, &[(10, 9), (17, 12)]));
        assert_eq!(s.area(), [8, 7, 12, 8]);
        assert_eq!(s.stored().len(), 12 * 8 * 4);
        // Writing outside the rectangle, then rubbing out.
        s[(3 * 30 + 25) * 4] = 9;
        assert_eq!(s.stored().len(), 30 * 20 * 4);
        s.trim();
        assert_eq!(s.area(), [8, 1, 20, 14]);
        assert_eq!(s[(3 * 30 + 25) * 4], 9);
        s.edit().fill(0);
        s.trim();
        assert_eq!((s.area(), s.bytes()), (NONE, 0));
        // Colour maps have another blank.
        let mut c = Sheet::<u32>::blank(8, 8);
        assert_eq!(c[9], crate::raster_tools::EMPTY);
        c[9] = 5;
        c.trim();
        assert_eq!((c.area(), c[9], c[63]), ([0, 0, 4, 4], 5, crate::raster_tools::EMPTY));
    }
    #[test]
    fn every_write_drops_the_stored_bytes() {
        let made = |s: &Sheet<u8>| { let mut n = false; s.packed(|_| { n = true; Ok(vec![1]) }).unwrap(); n };
        let mut s = Sheet::new(30, 20, dot(30, 20, &[(10, 9)]));
        assert!(made(&s) && !made(&s) && !made(&s.clone()));
        s[0] = 1;
        assert!(made(&s));
        s[4] = 1;
        assert!(made(&s), "packed in the middle of a stroke, then drawn on");
        s.edit()[8] = 1;
        assert!(made(&s));
        s.trim();
        assert!(made(&s), "another rectangle");
        s.trim();
        assert!(!made(&s));
        assert!(s.packed(|_| Err("no".into())).is_ok());
        s[0] = 2;
        assert!(s.packed(|_| Err("no".into())).is_err() && made(&s), "a failure is not kept");
    }
    #[test]
    fn a_part_must_fit() {
        assert!(Sheet::<u8>::part(10, 10, [8, 0, 4, 1], vec![0; 16], None).is_none());
        assert!(Sheet::<u8>::part(10, 10, [0, 0, 4, 1], vec![0; 12], None).is_none());
        assert!(Sheet::<u8>::part(10, 10, [u32::MAX, 0, 4, 1], vec![0; 16], None).is_none());
        assert!(Sheet::<u8>::part(10, 10, [6, 9, 4, 1], vec![7; 16], None).is_some_and(|s| s[(99) * 4] == 7));
    }
}
