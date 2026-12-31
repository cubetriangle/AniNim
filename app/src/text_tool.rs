//! The Text tool: the fonts installed, the letters laid out as outlines, and the typing.
//! On a vector layer the letters stay outlines; on the others they are painted.
use crate::model::{Mat, VStroke, Vector};
use crate::theme;
use eframe::egui::{self, pos2, vec2, Color32, Key, Rect, Stroke, Ui};
use std::sync::{Arc, OnceLock};

/// The font that comes with the app.
pub const OWN: &str = "Inter";
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Align { Left, Center, Right }
#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub font: String, pub bold: bool, pub italic: bool, pub size: f32, pub align: Align, pub vertical: bool,
    /// Room between lines and between letters, 1 and 0 as the font has them.
    pub line: f32, pub track: f32,
}
impl Default for Look { fn default() -> Self { Look { font: OWN.into(), bold: false, italic: false, size: 120.0, align: Align::Left, vertical: false, line: 1.0, track: 0.0 } } }
/// The text being typed, from `at`; `caret` is a place in its bytes.
#[derive(Clone, PartialEq, Debug)]
pub struct Typing { pub at: (f32, f32), pub text: String, pub caret: usize }

// ---------------------------------------------------------------- fonts

struct Fonts { db: fontdb::Database, /** Their names, in order. */ names: Vec<String> }
static FONTS: OnceLock<Fonts> = OnceLock::new();
fn read_fonts() -> Fonts {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let mut names: Vec<String> = db.faces().filter_map(|f| f.families.first().map(|n| n.0.clone())).filter(|n| !n.starts_with(['.', '@']) && n != OWN).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names.insert(0, OWN.into());
    Fonts { db, names }
}
/// The fonts installed. Reading them all can take a moment the first time: see `prepare`.
fn fonts() -> &'static Fonts { FONTS.get_or_init(read_fonts) }
/// Reads the fonts aside, as soon as the tool is taken.
fn prepare(ctx: &egui::Context) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let ctx = ctx.clone();
    ONCE.call_once(|| { crate::web::spawn(move || { fonts(); ctx.request_repaint() }); });
}
/// The file of a font, its place in it, and whether it leans by itself.
type Face = (Arc<Vec<u8>>, u32, bool);
fn face(l: &Look) -> Face {
    use std::sync::Mutex;
    type Kept = (String, bool, bool, Face);
    // The text is laid out at every frame while it is typed.
    static LAST: Mutex<Option<Kept>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = last.as_ref().filter(|k| k.0 == l.font && k.1 == l.bold && k.2 == l.italic) { return k.3.clone() }
    let found = if l.font == OWN { None } else {
        let db = &fonts().db;
        let q = fontdb::Query {
            families: &[fontdb::Family::Name(&l.font)], stretch: fontdb::Stretch::Normal,
            weight: if l.bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL }, style: if l.italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
        };
        db.query(&q).and_then(|id| {
            let leans = db.face(id).is_some_and(|f| f.style != fontdb::Style::Normal);
            db.with_face_data(id, |d, i| (Arc::new(d.to_vec()), i, leans))
        }).filter(|f| ttf_parser::Face::parse(&f.0, f.1).is_ok())
    };
    let f = found.unwrap_or_else(|| (Arc::new(theme::INTER.to_vec()), 0, false));
    *last = Some((l.font.clone(), l.bold, l.italic, f.clone()));
    f
}

// ---------------------------------------------------------------- letters

/// `m`: origin, scale, and how far the letters lean.
struct Outline { m: [f32; 4], cur: Vec<(f32, f32)>, done: Vec<Vec<(f32, f32)>> }
impl Outline {
    fn p(&self, x: f32, y: f32) -> (f32, f32) { (self.m[0] + (x + y * self.m[3]) * self.m[2], self.m[1] - y * self.m[2]) }
}
impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) { self.close(); let p = self.p(x, y); self.cur.push(p) }
    fn line_to(&mut self, x: f32, y: f32) { let p = self.p(x, y); self.cur.push(p) }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.cur.last().copied().unwrap_or_default(), self.p(x1, y1), self.p(x, y));
        for i in 1..=8 { let t = i as f32 / 8.0; let q = 1.0 - t; self.cur.push((q * q * a.0 + 2.0 * q * t * b.0 + t * t * c.0, q * q * a.1 + 2.0 * q * t * b.1 + t * t * c.1)) }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.cur.last().copied().unwrap_or_default(), self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            let q = 1.0 - t;
            let f = |a: f32, b: f32, c: f32, d: f32| q * q * q * a + 3.0 * q * q * t * b + 3.0 * q * t * t * c + t * t * t * d;
            self.cur.push((f(a.0, b.0, c.0, d.0), f(a.1, b.1, c.1, d.1)));
        }
    }
    fn close(&mut self) { if self.cur.len() > 2 { self.done.push(std::mem::take(&mut self.cur)) } else { self.cur.clear() } }
}

struct Laid { /** Bytes before the letter, and where it stands. */ glyphs: Vec<(char, f32, f32)>, /** Each place of the caret: bytes before it, and where. */ stops: Vec<(usize, f32, f32)> }
fn advance(f: &ttf_parser::Face, c: char) -> f32 { f.glyph_index(c).and_then(|g| f.glyph_hor_advance(g)).map_or(0.5, |a| a as f32 / f.units_per_em() as f32) }
fn kern(f: &ttf_parser::Face, a: char, b: char) -> f32 {
    let (Some(k), Some(a), Some(b)) = (f.tables().kern, f.glyph_index(a), f.glyph_index(b)) else { return 0.0 };
    k.subtables.into_iter().filter(|t| t.horizontal && !t.variable).find_map(|t| t.glyphs_kerning(a, b)).map_or(0.0, |k| k as f32 / f.units_per_em() as f32)
}
fn lay(t: &str, l: &Look, f: &ttf_parser::Face, own: &ttf_parser::Face, x: f32, y: f32) -> Laid {
    let em = f.units_per_em() as f32;
    let line = (f.ascender() as f32 - f.descender() as f32 + f.line_gap() as f32) / em * l.size * l.line;
    let wide = |c: char| advance(if f.glyph_index(c).is_some() { f } else { own }, c) * l.size + l.track;
    let mut out = Laid { glyphs: vec![], stops: vec![] };
    let mut from = 0;
    for (n, row) in t.split('\n').enumerate() {
        let n = n as f32;
        // From the start of the row to each letter, then to its end.
        let (mut at, mut last) = (vec![0.0], None);
        for c in row.chars() {
            if let (Some(p), Some(a)) = (last, at.last_mut()) { *a += kern(f, p, c) * l.size }
            at.push(at[at.len() - 1] + wide(c));
            last = Some(c);
        }
        let end = at[at.len() - 1];
        let back = match l.align { Align::Left => 0.0, Align::Center => end / 2.0, Align::Right => end };
        for (i, (b, c)) in row.char_indices().map(|(b, c)| (b, Some(c))).chain([(row.len(), None)]).enumerate() {
            let (px, py) = if l.vertical { (x - n * line, y + i as f32 * (line + l.track)) } else { (x + at[i] - back, y + n * line) };
            out.stops.push((from + b, px, py));
            if let Some(c) = c { out.glyphs.push((c, px, py)) }
        }
        from += row.len() + 1;
    }
    out
}
fn with<R>(l: &Look, f: impl FnOnce(&ttf_parser::Face, &ttf_parser::Face, bool) -> R) -> Option<R> {
    let (data, i, leans) = face(l);
    let mut a = ttf_parser::Face::parse(&data, i).ok()?;
    // One file for every weight: the bold is asked of it.
    if l.bold { a.set_variation(ttf_parser::Tag::from_bytes(b"wght"), 700.0); }
    let own = ttf_parser::Face::parse(theme::INTER, 0).ok()?;
    Some(f(&a, &own, l.italic && !leans))
}
/// The letters as filled strokes, one for each; inner contours become holes.
pub fn strokes(t: &str, l: &Look, x: f32, y: f32, style: usize) -> Vec<VStroke> {
    with(l, |f, own, lean| {
        let mut out = vec![];
        for (c, x, y) in lay(t, l, f, own, x, y).glyphs {
            let f = if f.glyph_index(c).is_some() { f } else { own };
            let Some(g) = f.glyph_index(c) else { continue };
            let mut o = Outline { m: [x, y, l.size / f.units_per_em() as f32, if lean { 0.2 } else { 0.0 }], cur: vec![], done: vec![] };
            f.outline_glyph(g, &mut o);
            ttf_parser::OutlineBuilder::close(&mut o);
            let mut polys: Vec<Vec<[f32; 3]>> = o.done.into_iter().map(|c| c.into_iter().map(|p| [p.0, p.1, 0.0]).collect()).collect();
            if polys.is_empty() { continue }
            // Contours that run over each other are filled as one: a stroke for each letter is enough.
            let first = polys.remove(0);
            out.push(VStroke { fill: true, holes: polys, winding: true, ..VStroke::line(first, style) });
        }
        out
    }).unwrap_or_default()
}
/// The places of the caret: bytes before it, and where it stands.
fn stops(t: &Typing, l: &Look) -> Vec<(usize, f32, f32)> { with(l, |f, own, _| lay(&t.text, l, f, own, t.at.0, t.at.1).stops).unwrap_or_default() }

// ---------------------------------------------------------------- typing

impl Typing {
    pub fn new(at: (f32, f32)) -> Self { Typing { at, text: String::new(), caret: 0 } }
    fn put(&mut self, s: &str) {
        let s: String = s.replace("\r\n", "\n").chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        self.text.insert_str(self.caret, &s);
        self.caret += s.len();
    }
    fn before(&self) -> usize { self.text[..self.caret].char_indices().next_back().map_or(0, |c| c.0) }
    fn after(&self) -> usize { self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8()) }
    fn line(&self) -> (usize, usize) { (self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1), self.text[self.caret..].find('\n').map_or(self.text.len(), |i| self.caret + i)) }
    /// To the nearest place of the caret, on the row above or below.
    fn row(&mut self, l: &Look, up: bool) {
        let (a, b) = self.line();
        let s = stops(self, l);
        let Some(me) = s.iter().find(|s| s.0 == self.caret).copied() else { return };
        let to = if up { if a == 0 { self.caret = 0; return } a - 1 } else { if b == self.text.len() { self.caret = b; return } b + 1 };
        let old = std::mem::replace(&mut self.caret, to);
        let (a, b) = self.line();
        self.caret = s.iter().filter(|s| (a..=b).contains(&s.0)).min_by(|p, q| (p.1 - me.1).abs().total_cmp(&(q.1 - me.1).abs())).map_or(old, |s| s.0);
    }
    /// What the keyboard says. True once the text is finished.
    pub fn events(&mut self, l: &Look, events: &[egui::Event]) -> bool {
        for e in events {
            match e {
                egui::Event::Text(s) | egui::Event::Paste(s) => self.put(s),
                egui::Event::Key { key, pressed: true, modifiers: m, .. } => match key {
                    Key::Escape => return true,
                    Key::Enter if m.command => return true,
                    Key::Enter => self.put("\n"),
                    Key::Backspace => { let a = self.before(); self.text.replace_range(a..self.caret, ""); self.caret = a }
                    Key::Delete => { let b = self.after(); self.text.replace_range(self.caret..b, "") }
                    // Down the column, letters follow each other from top to bottom.
                    Key::ArrowLeft if !l.vertical => self.caret = self.before(),
                    Key::ArrowRight if !l.vertical => self.caret = self.after(),
                    Key::ArrowUp if l.vertical => self.caret = self.before(),
                    Key::ArrowDown if l.vertical => self.caret = self.after(),
                    Key::ArrowUp | Key::ArrowDown => self.row(l, *key == Key::ArrowUp),
                    Key::Home => self.caret = self.line().0,
                    Key::End => self.caret = self.line().1,
                    _ => {}
                },
                _ => {}
            }
        }
        false
    }
    /// A click on the text puts the caret there; false beside it.
    pub fn click(&mut self, l: &Look, q: (f32, f32)) -> bool {
        let Some(r) = bounds(&strokes(&self.text, l, self.at.0, self.at.1, 0)) else { return false };
        if !r.expand(l.size * 0.15).contains(pos2(q.0, q.1)) { return false }
        // The middle of the letters is above the line they stand on.
        let y = q.1 + l.size * 0.35;
        if let Some(s) = stops(self, l).iter().min_by(|a, b| { let d = |s: &(usize, f32, f32)| (s.1 - q.0).hypot((s.2 - y) * 3.0); d(a).total_cmp(&d(b)) }) { self.caret = s.0 }
        true
    }
}
fn bounds(v: &[VStroke]) -> Option<Rect> {
    let mut r = Rect::NOTHING;
    for p in v.iter().flat_map(|s| &s.pts) { r.extend_with(pos2(p[0], p[1])) }
    r.is_positive().then_some(r)
}
/// The text being typed, as it will be, with its caret. `m`: from the layer to the screen.
pub fn draw(p: &egui::Painter, t: &Typing, l: &Look, colors: &[[u8; 4]], style: usize, m: Mat) {
    let at = |x: f32, y: f32| { let q = m.apply(x, y); pos2(q.0, q.1) };
    let v = strokes(&t.text, l, t.at.0, t.at.1, style);
    if let Some(r) = bounds(&v) {
        // A picture of it, made again only when something changed.
        let r = r.expand(2.0);
        let k = (m.factor() * p.ctx().pixels_per_point()).min(2048.0 / r.width().max(r.height())).max(1e-3);
        type Kept = (Typing, Look, Vec<[u8; 4]>, usize, u32, egui::TextureHandle);
        let id = egui::Id::new("text being typed");
        let kept = p.ctx().data(|d| d.get_temp::<Kept>(id)).filter(|c| (c.0.at, &c.0.text) == (t.at, &t.text) && c.1 == *l && c.2 == colors && c.3 == style && c.4 == k.to_bits());
        let tex = kept.map(|c| c.5).unwrap_or_else(|| {
            let mut pm = crate::node_fx::blank((r.width() * k).ceil().max(1.0) as u32, (r.height() * k).ceil().max(1.0) as u32);
            crate::render::draw_vector(&mut pm, &Vector::of(v), colors, Mat::scale(k).mul(Mat::translate(-r.min.x, -r.min.y)));
            let h = p.ctx().load_texture("text", crate::render::image(&pm), egui::TextureOptions::LINEAR);
            p.ctx().data_mut(|d| d.insert_temp::<Kept>(id, (t.clone(), l.clone(), colors.to_vec(), style, k.to_bits(), h.clone())));
            h
        });
        let mut mesh = egui::Mesh::with_texture(tex.id());
        let [w, h] = tex.size().map(|s| s as f32 / k);
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] { mesh.vertices.push(egui::epaint::Vertex { pos: at(r.min.x + x * w, r.min.y + y * h), uv: pos2(x, y), color: Color32::WHITE }) }
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        p.add(mesh);
    }
    let (x, y) = stops(t, l).iter().find(|s| s.0 == t.caret).map_or(t.at, |s| (s.1, s.2));
    p.line_segment([at(x, y + l.size * 0.2), at(x, y - l.size * 0.8)], Stroke::new(1.5_f32, theme::accent()));
}

/// The font of the tool: its name, then the list, with a search.
pub fn font(ui: &mut Ui, l: &mut Look) {
    prepare(ui.ctx());
    let id = egui::Id::new("text fonts").with(ui.id());
    let r = ui.add_sized([140.0, 26.0], egui::Button::new(egui::RichText::new(&l.font)).truncate()).on_hover_text("Font");
    if r.clicked() { crate::popup::open(ui.ctx(), id, r.rect.left_bottom() + vec2(0.0, 4.0)); ui.data_mut(|d| d.insert_temp(id, String::new())) }
    crate::popup::show(ui.ctx(), id, |ui| {
        let mut q: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let e = ui.add(egui::TextEdit::singleline(&mut q).hint_text("Search").margin(vec2(8.0, 4.0)).desired_width(f32::INFINITY));
        if ui.memory(|m| m.focused().is_none()) { e.request_focus() }
        let own = [OWN.to_string()];
        let names = FONTS.get().map_or(&own[..], |f| &f.names[..]);
        let low = q.to_lowercase();
        let list: Vec<&String> = names.iter().filter(|n| n.to_lowercase().contains(&low)).collect();
        let row = 24.0;
        egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show_rows(ui, row, list.len(), |ui, range| for n in &list[range] {
            if ui.add_sized([ui.available_width(), row], egui::Button::new(n.as_str()).rounding(crate::popup::ROW).selected(**n == l.font)).clicked() { l.font = n.to_string(); crate::popup::close(ui) }
        });
        if FONTS.get().is_none() { ui.weak("Reading the fonts…"); }
        ui.data_mut(|d| d.insert_temp(id, q));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(key: Key) -> egui::Event { egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE } }
    #[test]
    fn typing_moves_and_corrects() {
        let (mut t, l) = (Typing::new((0.0, 0.0)), Look::default());
        t.events(&l, &[egui::Event::Text("Été".into()), key(Key::Enter), egui::Event::Text("nu".into())]);
        assert_eq!((t.text.as_str(), t.caret), ("Été\nnu", t.text.len()));
        t.events(&l, &[key(Key::ArrowUp), key(Key::Home), key(Key::ArrowRight), key(Key::Delete)]);
        assert_eq!((t.text.as_str(), t.caret), ("Éé\nnu", 2));
        t.events(&l, &[key(Key::Backspace), key(Key::End), egui::Event::Paste("a\r\nb".into())]);
        assert_eq!(t.text, "éa\nb\nnu");
        assert!(t.events(&l, &[key(Key::Escape)]));
        // On the first letter, or beside the text.
        assert!(t.click(&l, (2.0, -30.0)) && t.caret == 0);
        assert!(!t.click(&l, (5000.0, 0.0)));
    }
    #[test]
    fn letters_follow_the_look() {
        let l = Look::default();
        let b = |t: &str, l: &Look| bounds(&strokes(t, l, 0.0, 0.0, 0)).unwrap();
        let left = b("Hello", &l);
        assert!(left.min.x >= 0.0 && left.max.y < 5.0 && left.min.y < -60.0, "{left:?}");
        let right = b("Hello", &Look { align: Align::Right, ..l.clone() });
        let mid = b("Hello", &Look { align: Align::Center, ..l.clone() });
        assert!(right.max.x <= 0.5 && mid.center().x.abs() < 6.0, "{right:?} {mid:?}");
        assert!(b("Hello", &Look { bold: true, ..l.clone() }).width() > left.width() + 1.0, "the bold of Inter");
        assert!(b("Hello", &Look { track: 20.0, ..l.clone() }).width() > left.width() + 75.0);
        assert!(b("I", &Look { italic: true, ..l.clone() }).width() > b("I", &l).width() + 10.0);
        let (one, two) = (b("H\nH", &l), b("H\nH", &Look { line: 2.0, ..l.clone() }));
        assert!(two.height() > one.height() + 100.0);
        assert!(b("HHH", &Look { vertical: true, ..l.clone() }).height() > 300.0);
        // A font that is not there: the app's own.
        assert_eq!(b("Hello", &Look { font: "No such font".into(), ..l }), left);
    }
    /// Every font installed lays a word out without stopping the app.
    #[test]
    fn fonts_of_the_system_are_listed_and_read() {
        let f = fonts();
        assert_eq!(f.names[0], OWN);
        for n in f.names.iter().take(40) { strokes("Aé", &Look { font: n.clone(), bold: true, italic: true, ..Look::default() }, 0.0, 0.0, 0); }
    }
}
