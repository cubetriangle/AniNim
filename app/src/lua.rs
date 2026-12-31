//! Lua for addons, inside the app: the language and its `string`, `table` and `math`, without what
//! reaches files or programs (`io`, `os`, `require`), coroutines, `goto` and the bit operators.
//! Numbers are all real numbers, as in Lua 5.1, and text counts in letters rather than bytes.
//! Everything made during a run lives until its end; time and memory are limited.
use crate::script::{Fault, Scene, BUILT, V};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

const MAX_TEXT: usize = 1 << 20;
/// Bytes of text, and other things (tables, their entries, functions), alive at once.
const MAX_BYTES: usize = 128 << 20;
const MAX_THINGS: usize = 3_000_000;
const MAX_DEEP: u32 = 15_000;
const MAX_NEST: u32 = 100;

// ---------------------------------------------------------------- values

thread_local! { static BYTES: Cell<usize> = const { Cell::new(0) }; }
#[derive(PartialEq, Eq, Hash, Debug)]
struct Text(String);
impl Drop for Text { fn drop(&mut self) { let n = self.0.len(); let _ = BYTES.try_with(|b| b.set(b.get().saturating_sub(n))); } }
type Str = Rc<Text>;
fn text(s: impl Into<String>) -> Str { let s = s.into(); BYTES.with(|b| b.set(b.get() + s.len())); Rc::new(Text(s)) }

#[derive(Clone, Debug)]
enum Val { Nil, Bool(bool), Num(f64), Str(Str), Table(u32), Func(u32), Native(&'static str), Layer(u32), Effect(u32) }
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key { Bool(bool), Num(u64), Str(Str), Table(u32), Func(u32), Native(&'static str), Layer(u32), Effect(u32) }
impl Val {
    fn kind(&self) -> &'static str {
        match self { Val::Nil => "nil", Val::Bool(_) => "boolean", Val::Num(_) => "number", Val::Str(_) => "string", Val::Table(_) => "table", Val::Func(_) | Val::Native(_) => "function", Val::Layer(_) => "layer", Val::Effect(_) => "effect" }
    }
    fn truth(&self) -> bool { !matches!(self, Val::Nil | Val::Bool(false)) }
    fn nil(&self) -> bool { matches!(self, Val::Nil) }
    fn key(&self) -> Option<Key> {
        Some(match self {
            Val::Nil => return None, Val::Num(n) if n.is_nan() => return None,
            Val::Num(n) => Key::Num((n + 0.0).to_bits()), Val::Bool(b) => Key::Bool(*b), Val::Str(s) => Key::Str(s.clone()),
            Val::Table(i) => Key::Table(*i), Val::Func(i) => Key::Func(*i), Val::Native(n) => Key::Native(n), Val::Layer(i) => Key::Layer(*i), Val::Effect(i) => Key::Effect(*i),
        })
    }
    fn same(&self, o: &Val) -> bool {
        match (self, o) { (Val::Nil, Val::Nil) => true, (Val::Num(a), Val::Num(b)) => a == b, (Val::Str(a), Val::Str(b)) => a == b, (Val::Nil, _) | (_, Val::Nil) | (Val::Num(_), _) => false, _ => self.key() == o.key() }
    }
    fn num(&self) -> Option<f64> { match self { Val::Num(n) => Some(*n), Val::Str(s) => number(&s.0), _ => None } }
    fn show(&self) -> String {
        match self {
            Val::Nil => "nil".into(), Val::Bool(b) => b.to_string(), Val::Num(n) => shown(*n), Val::Str(s) => s.0.clone(),
            Val::Table(i) | Val::Func(i) | Val::Layer(i) | Val::Effect(i) => format!("{}: {i}", self.kind()), Val::Native(n) => format!("function: {n}"),
        }
    }
}
impl From<Key> for Val {
    fn from(k: Key) -> Val { match k { Key::Bool(b) => Val::Bool(b), Key::Num(n) => Val::Num(f64::from_bits(n)), Key::Str(s) => Val::Str(s), Key::Table(i) => Val::Table(i), Key::Func(i) => Val::Func(i), Key::Native(n) => Val::Native(n), Key::Layer(i) => Val::Layer(i), Key::Effect(i) => Val::Effect(i) } }
}
fn shown(n: f64) -> String {
    if n.is_nan() { return "nan".into() }
    if n.is_infinite() { return if n > 0.0 { "inf" } else { "-inf" }.into() }
    if n == n.trunc() && n.abs() < 1e15 { return format!("{n:.0}") }
    let r: f64 = format!("{n:.13e}").parse().unwrap_or(n);
    if r.abs() >= 1e15 || r.abs() < 1e-4 { format!("{r:e}") } else { r.to_string() }
}
fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or(s.strip_prefix("0X")) { return u64::from_str_radix(h, 16).ok().map(|n| n as f64) }
    // Not "inf" or "nan", which Rust would take.
    if !s.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c)) { return None }
    s.parse().ok()
}

/// The items 1, 2, 3…, then the others in the order they came. One set to nil keeps its place
/// until the table grows, so that a table can be emptied while it is walked through.
#[derive(Default)]
struct Table { arr: Vec<Val>, list: Vec<(Key, Val)>, at: HashMap<Key, usize>, dead: usize, meta: Option<u32> }
fn place(k: &Val, len: usize) -> Option<usize> { match k { Val::Num(n) if *n >= 1.0 && *n <= len as f64 && *n == n.trunc() => Some(*n as usize - 1), _ => None } }
impl Table {
    fn get(&self, k: &Val) -> Val {
        if let Some(i) = place(k, self.arr.len()) { return self.arr[i].clone() }
        if self.list.is_empty() { return Val::Nil }
        k.key().and_then(|k| self.at.get(&k)).map_or(Val::Nil, |i| self.list[*i].1.clone())
    }
    /// How many entries it gained.
    fn set(&mut self, k: Val, v: Val) -> usize {
        if let Some(i) = place(&k, self.arr.len()) {
            self.arr[i] = v;
            while self.arr.last().is_some_and(Val::nil) { self.arr.pop(); }
            return 0;
        }
        let Some(key) = k.key() else { return 0 };
        if let Some(&i) = self.at.get(&key) {
            let was = self.list[i].1.nil();
            if was && !v.nil() { self.dead -= 1 } else if !was && v.nil() { self.dead += 1 }
            self.list[i].1 = v;
            return 0;
        }
        if v.nil() { return 0 }
        if matches!(k, Val::Num(n) if n == self.arr.len() as f64 + 1.0) {
            self.arr.push(v);
            // Those that were waiting for this one.
            while !self.list.is_empty() {
                let Some(&i) = self.at.get(&Key::Num((self.arr.len() as f64 + 1.0).to_bits())) else { break };
                if self.list[i].1.nil() { break }
                self.dead += 1;
                self.arr.push(std::mem::replace(&mut self.list[i].1, Val::Nil));
            }
            return 1;
        }
        if self.dead > 16 && self.dead > self.list.len() / 2 {
            self.list.retain(|e| !e.1.nil());
            self.at = self.list.iter().enumerate().map(|(i, e)| (e.0.clone(), i)).collect();
            self.dead = 0;
        }
        self.at.insert(key.clone(), self.list.len());
        self.list.push((key, v));
        1
    }
    /// What comes after a key; None when the key is not there.
    fn next(&self, k: &Val) -> Option<Option<(Val, Val)>> {
        let mut i = if k.nil() { 0 } else if let Some(i) = place(k, self.arr.len()) { i + 1 } else { self.arr.len() + 1 + *self.at.get(&k.key()?)? };
        while i < self.arr.len() { if !self.arr[i].nil() { return Some(Some((Val::Num(i as f64 + 1.0), self.arr[i].clone()))) } i += 1 }
        Some(self.list[i - self.arr.len()..].iter().find(|e| !e.1.nil()).map(|e| (e.0.clone().into(), e.1.clone())))
    }
}

// ---------------------------------------------------------------- reading

#[derive(Clone, PartialEq, Debug)]
enum Tok { Num(f64), Str(String), Id(String), Op(&'static str), Eof }
const WORDS: [&str; 22] = ["and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while"];
const OPS: [&str; 32] = ["...", "..", "==", "~=", "<=", ">=", "//", "::", "<<", ">>", "+", "-", "*", "/", "%", "^", "#", "<", ">", "=", "(", ")", "{", "}", "[", "]", ";", ":", ",", ".", "&", "|"];
type Read<T> = Result<T, Fault>;
fn bad<T>(line: usize, text: impl Into<String>) -> Read<T> { Err(Fault { line, text: text.into() }) }

fn words(src: &str) -> Read<Vec<(Tok, usize)>> {
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut line, mut out) = (0, 1, vec![]);
    // `[[ … ]]` and `[=[ … ]=]`: where the text starts, and how many =.
    let long = |i: usize| -> Option<(usize, usize)> { if c.get(i) != Some(&'[') { return None } let mut k = i + 1; while c.get(k) == Some(&'=') { k += 1 } (c.get(k) == Some(&'[')).then_some((k + 1, k - i - 1)) };
    let close = |mut i: usize, n: usize| -> Option<usize> { while i < c.len() { if c[i] == ']' && c.get(i + n + 1) == Some(&']') && c[i + 1..=i + n].iter().all(|x| *x == '=') { return Some(i) } i += 1 } None };
    while i < c.len() {
        let ch = c[i];
        if ch == '\n' { line += 1; i += 1; continue }
        if ch.is_whitespace() || ch == '\u{feff}' { i += 1; continue }
        let note = ch == '-' && c.get(i + 1) == Some(&'-');
        if let Some((a, n)) = long(if note { i + 2 } else { i }) {
            let Some(b) = close(a, n) else { return bad(line, "this [[ is never closed") };
            let at = line;
            line += c[a..b].iter().filter(|x| **x == '\n').count();
            if !note { let s: String = c[a..b].iter().collect(); let s = s.replace("\r\n", "\n"); out.push((Tok::Str(s.strip_prefix('\n').unwrap_or(&s).to_string()), at)) }
            i = b + n + 2;
            continue;
        }
        if note { while i < c.len() && c[i] != '\n' { i += 1 } continue }
        if ch.is_alphabetic() || ch == '_' {
            let s = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') { i += 1 }
            let w: String = c[s..i].iter().collect();
            out.push((match WORDS.iter().find(|x| **x == w) { Some(k) => Tok::Op(k), None => Tok::Id(w) }, line));
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let s = i;
            let hex = ch == '0' && matches!(c.get(i + 1), Some('x' | 'X'));
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.' || (!hex && "+-".contains(c[i]) && "eE".contains(c[i - 1]))) { i += 1 }
            let t: String = c[s..i].iter().collect();
            match number(&t) { Some(n) => out.push((Tok::Num(n), line)), None => return bad(line, format!("{t} is not a number")) }
            continue;
        }
        if ch == '"' || ch == '\'' {
            let mut t = String::new();
            i += 1;
            loop {
                match c.get(i) {
                    None | Some('\n') => return bad(line, format!("this text has no closing {ch}")),
                    Some(x) if *x == ch => { i += 1; break }
                    Some('\\') => {
                        i += 1;
                        let hex = |a: usize, b: usize| c.get(a..b).and_then(|h| u32::from_str_radix(&h.iter().collect::<String>(), 16).ok()).and_then(char::from_u32);
                        match c.get(i) {
                            Some('n') => t.push('\n'), Some('t') => t.push('\t'), Some('r') => t.push('\r'), Some('a') => t.push('\u{7}'), Some('b') => t.push('\u{8}'), Some('f') => t.push('\u{c}'), Some('v') => t.push('\u{b}'),
                            Some('\n') => { line += 1; t.push('\n') }
                            Some('z') => { while c.get(i + 1).is_some_and(|x| x.is_whitespace()) { i += 1; if c[i] == '\n' { line += 1 } } }
                            Some('x') => { let Some(x) = hex(i + 1, i + 3) else { return bad(line, "\\x takes two hexadecimal digits") }; t.push(x); i += 2 }
                            Some('u') => { let e = c[i..].iter().take(12).position(|x| *x == '}'); let Some(x) = e.and_then(|e| hex(i + 2, i + e)) else { return bad(line, "\\u{…} takes the number of a letter") }; t.push(x); i += e.unwrap_or(0) }
                            Some(d) if d.is_ascii_digit() => { let mut n = 0; let mut k = 0; while k < 3 { let Some(d) = c.get(i + k).and_then(|d| d.to_digit(10)) else { break }; n = n * 10 + d; k += 1 } t.push(char::from_u32(n).unwrap_or('?')); i += k - 1 }
                            Some(x @ ('\\' | '"' | '\'')) => t.push(*x),
                            _ => return bad(line, "unknown \\ in this text"),
                        }
                        i += 1;
                    }
                    Some(x) => { t.push(*x); i += 1 }
                }
            }
            out.push((Tok::Str(t), line));
            continue;
        }
        let Some(o) = OPS.iter().find(|o| o.chars().enumerate().all(|(k, x)| c.get(i + k) == Some(&x))) else { return bad(line, format!("{ch} is not expected here")) };
        out.push((Tok::Op(o), line));
        i += o.len();
    }
    out.push((Tok::Eof, line));
    Ok(out)
}

#[derive(Clone, Copy, PartialEq)]
enum O { Add, Sub, Mul, Div, Floor, Mod, Pow, Cat, Eq, Ne, Lt, Le, Gt, Ge, And, Or }
struct Ex { line: usize, e: E }
enum E {
    Nil, Bool(bool), Num(f64), Str(Str), Dots, Local(usize), Up(usize), Global(Str), Index(Box<Ex>, Box<Ex>), Call(Box<Ex>, Vec<Ex>), Method(Box<Ex>, Str, Vec<Ex>),
    Func(Rc<Proto>), Bin(O, Box<Ex>, Box<Ex>), Not(Box<Ex>), Neg(Box<Ex>), Len(Box<Ex>), Table(Vec<(Option<Ex>, Ex)>), One(Box<Ex>),
}
type Block = Vec<St>;
struct St { line: usize, s: S }
enum S {
    Local(usize, usize, Vec<Ex>), Assign(Vec<Ex>, Vec<Ex>), Do(Ex), Block(Block), While(Ex, Block), Repeat(Block, Ex), If(Vec<(Ex, Block)>, Block),
    Count(usize, Box<[Ex; 3]>, Block), Each(usize, usize, Vec<Ex>, Block), Func(usize, Rc<Proto>), Return(Vec<Ex>), Break,
}
/// A function as written: `ups` are the names it takes from around it, from the locals of the
/// function it is in (true) or from what that one took itself.
struct Proto { params: usize, dots: bool, slots: usize, ups: Vec<(bool, usize)>, body: Block }
#[derive(Default)]
struct Making { locals: Vec<String>, ups: Vec<(String, bool, usize)>, slots: usize, dots: bool, loops: u32 }
struct Reader { t: Vec<(Tok, usize)>, i: usize, nest: u32, fns: Vec<Making> }
impl Reader {
    fn line(&self) -> usize { self.t[self.i].1 }
    fn is(&self, o: &str) -> bool { matches!(&self.t[self.i].0, Tok::Op(x) if *x == o) }
    fn eat(&mut self, o: &str) -> bool { let y = self.is(o); if y { self.i += 1 } y }
    fn said(&self) -> String { match &self.t[self.i].0 { Tok::Num(n) => shown(*n), Tok::Str(_) => "a text".into(), Tok::Id(s) => s.clone(), Tok::Op(o) => o.to_string(), Tok::Eof => "the end of the file".into() } }
    fn need(&mut self, o: &str) -> Read<()> { if self.eat(o) { Ok(()) } else { bad(self.line(), format!("{o} expected, {} found", self.said())) } }
    fn close(&mut self, o: &str, from: usize) -> Read<()> { if self.eat(o) { Ok(()) } else { bad(self.line(), format!("{o} expected, {} found (it closes line {from})", self.said())) } }
    fn id(&mut self) -> Read<String> { match self.t[self.i].0.clone() { Tok::Id(s) => { self.i += 1; Ok(s) } _ => bad(self.line(), format!("a name expected, {} found", self.said())) } }
    fn now(&mut self) -> &mut Making { self.fns.last_mut().unwrap() }
    fn local(&mut self, n: String) -> usize { let m = self.now(); m.locals.push(n); m.slots = m.slots.max(m.locals.len()); m.locals.len() - 1 }
    fn find(&mut self, at: usize, n: &str) -> Option<E> {
        let m = &self.fns[at];
        if let Some(i) = m.locals.iter().rposition(|x| x == n) { return Some(E::Local(i)) }
        if let Some(i) = m.ups.iter().position(|x| x.0 == n) { return Some(E::Up(i)) }
        if at == 0 { return None }
        let (own, i) = match self.find(at - 1, n)? { E::Local(i) => (true, i), E::Up(i) => (false, i), _ => return None };
        self.fns[at].ups.push((n.to_string(), own, i));
        Some(E::Up(self.fns[at].ups.len() - 1))
    }
    fn deeper<T>(&mut self, f: impl FnOnce(&mut Self) -> Read<T>) -> Read<T> {
        self.nest += 1;
        if self.nest > MAX_NEST { return bad(self.line(), "this is nested too deep") }
        let r = f(self);
        self.nest -= 1;
        r
    }
    /// Statements up to the word that closes them, which is left; their locals stay in sight.
    fn open_block(&mut self) -> Read<Block> {
        self.deeper(|r| {
            let mut v = vec![];
            loop {
                while r.eat(";") {}
                if ["end", "else", "elseif", "until"].iter().any(|w| r.is(w)) || r.t[r.i].0 == Tok::Eof { return Ok(v) }
                let line = r.line();
                let last = r.is("return");
                v.push(St { line, s: r.statement()? });
                if last { while r.eat(";") {} return Ok(v) }
            }
        })
    }
    fn block(&mut self) -> Read<Block> { let n = self.now().locals.len(); let b = self.open_block(); self.now().locals.truncate(n); b }
    fn body(&mut self, from: usize) -> Read<Block> { self.now().loops += 1; let b = self.block(); self.now().loops -= 1; let b = b?; self.close("end", from)?; Ok(b) }
    fn statement(&mut self) -> Read<S> {
        let line = self.line();
        if self.eat("local") {
            if self.eat("function") { let n = self.id()?; let slot = self.local(n); return Ok(S::Func(slot, self.function(false, line)?)) }
            let mut names = vec![];
            loop { names.push(self.id()?); if self.eat("<") { self.id()?; self.need(">")? } if !self.eat(",") { break } }
            let v = if self.eat("=") { self.list()? } else { vec![] };
            let (n, slot) = (names.len(), self.now().locals.len());
            for x in names { self.local(x); }
            return Ok(S::Local(slot, n, v));
        }
        if self.eat("if") {
            let mut arms = vec![];
            loop {
                let c = self.expr()?;
                self.need("then")?;
                arms.push((c, self.block()?));
                if self.eat("elseif") { continue }
                let other = if self.eat("else") { self.block()? } else { vec![] };
                self.close("end", line)?;
                return Ok(S::If(arms, other));
            }
        }
        if self.eat("while") { let c = self.expr()?; self.need("do")?; return Ok(S::While(c, self.body(line)?)) }
        if self.eat("do") { let b = self.block()?; self.close("end", line)?; return Ok(S::Block(b)) }
        if self.eat("repeat") {
            let n = self.now().locals.len();
            self.now().loops += 1;
            let b = self.open_block()?;
            self.now().loops -= 1;
            self.close("until", line)?;
            // The condition sees the locals of the block.
            let c = self.expr()?;
            self.now().locals.truncate(n);
            return Ok(S::Repeat(b, c));
        }
        if self.eat("for") {
            let mut names = vec![self.id()?];
            let keep = self.now().locals.len();
            let s = if self.eat("=") {
                let a = self.expr()?;
                self.need(",")?;
                let b = self.expr()?;
                let c = if self.eat(",") { self.expr()? } else { Ex { line, e: E::Num(1.0) } };
                self.need("do")?;
                let slot = self.local(names.remove(0));
                S::Count(slot, Box::new([a, b, c]), self.body(line)?)
            } else {
                while self.eat(",") { names.push(self.id()?) }
                self.need("in")?;
                let v = self.list()?;
                self.need("do")?;
                let n = names.len();
                for x in names { self.local(x); }
                S::Each(keep, n, v, self.body(line)?)
            };
            self.now().locals.truncate(keep);
            return Ok(s);
        }
        if self.eat("function") {
            let n = self.id()?;
            let mut to = self.name(n, line);
            let mut own = false;
            while !own && (self.is(".") || self.is(":")) {
                own = self.eat(":") || !self.eat(".");
                let k = text(self.id()?);
                to = Ex { line, e: E::Index(Box::new(to), Box::new(Ex { line, e: E::Str(k) })) };
            }
            let f = Ex { line, e: E::Func(self.function(own, line)?) };
            return Ok(S::Assign(vec![to], vec![f]));
        }
        if self.eat("return") {
            let none = ["end", "else", "elseif", "until", ";"].iter().any(|w| self.is(w)) || self.t[self.i].0 == Tok::Eof;
            return Ok(S::Return(if none { vec![] } else { self.list()? }));
        }
        if self.eat("break") { return if self.now().loops > 0 { Ok(S::Break) } else { bad(line, "break outside of a loop") } }
        if self.is("goto") || self.is("::") { return bad(line, "goto is not offered here") }
        let e = self.suffixed()?;
        if self.is("=") || self.is(",") {
            let mut to = vec![e];
            while self.eat(",") { to.push(self.suffixed()?) }
            self.need("=")?;
            if let Some(x) = to.iter().find(|x| !matches!(x.e, E::Local(_) | E::Up(_) | E::Global(_) | E::Index(..))) { return bad(x.line, "nothing can be stored there") }
            return Ok(S::Assign(to, self.list()?));
        }
        if matches!(e.e, E::Call(..) | E::Method(..)) { Ok(S::Do(e)) } else { bad(line, format!("= or a call expected, {} found", self.said())) }
    }
    fn function(&mut self, own: bool, from: usize) -> Read<Rc<Proto>> {
        self.fns.push(Making::default());
        if own { self.local("self".into()); }
        self.need("(")?;
        while !self.is(")") {
            if self.eat("...") { self.now().dots = true; break }
            let n = self.id()?;
            self.local(n);
            if !self.eat(",") { break }
        }
        self.need(")")?;
        let params = self.now().locals.len();
        let body = self.open_block()?;
        self.close("end", from)?;
        let m = self.fns.pop().unwrap();
        Ok(Rc::new(Proto { params, dots: m.dots, slots: m.slots, ups: m.ups.into_iter().map(|u| (u.1, u.2)).collect(), body }))
    }
    fn name(&mut self, n: String, line: usize) -> Ex { let at = self.fns.len() - 1; let e = self.find(at, &n).unwrap_or_else(|| E::Global(text(n))); Ex { line, e } }
    fn list(&mut self) -> Read<Vec<Ex>> { let mut v = vec![self.expr()?]; while self.eat(",") { v.push(self.expr()?) } Ok(v) }
    fn suffixed(&mut self) -> Read<Ex> {
        let line = self.line();
        let mut e = if self.eat("(") { let e = self.expr()?; self.close(")", line)?; Ex { line, e: E::One(Box::new(e)) } } else {
            match self.t[self.i].0.clone() { Tok::Id(n) => { self.i += 1; self.name(n, line) } _ => return bad(line, format!("a value expected, {} found", self.said())) }
        };
        for _ in 0..200 {
            let line = self.line();
            if self.eat(".") { let k = text(self.id()?); e = Ex { line, e: E::Index(Box::new(e), Box::new(Ex { line, e: E::Str(k) })) } }
            else if self.eat("[") { let k = self.expr()?; self.need("]")?; e = Ex { line, e: E::Index(Box::new(e), Box::new(k)) } }
            else if self.eat(":") { let k = text(self.id()?); match self.args()? { Some(a) => e = Ex { line, e: E::Method(Box::new(e), k, a) }, None => return bad(line, "( expected after the name of a method") } }
            else if let Some(a) = self.args()? { e = Ex { line, e: E::Call(Box::new(e), a) } }
            else { return Ok(e) }
        }
        bad(line, "this is too long: cut it in several lines")
    }
    fn args(&mut self) -> Read<Option<Vec<Ex>>> {
        let line = self.line();
        if self.is("{") { return Ok(Some(vec![self.simple()?])) }
        if let Tok::Str(s) = &self.t[self.i].0 { let e = E::Str(text(s.clone())); self.i += 1; return Ok(Some(vec![Ex { line, e }])) }
        if !self.eat("(") { return Ok(None) }
        let v = if self.is(")") { vec![] } else { self.list()? };
        self.close(")", line)?;
        Ok(Some(v))
    }
    fn simple(&mut self) -> Read<Ex> {
        let line = self.line();
        let e = match self.t[self.i].0.clone() {
            Tok::Num(n) => E::Num(n), Tok::Str(s) => E::Str(text(s)), Tok::Op("nil") => E::Nil, Tok::Op("true") => E::Bool(true), Tok::Op("false") => E::Bool(false),
            Tok::Op("...") => if self.now().dots { E::Dots } else { return bad(line, "... outside of a function that takes it") },
            Tok::Op("function") => { self.i += 1; return Ok(Ex { line, e: E::Func(self.function(false, line)?) }) }
            Tok::Op("{") => {
                self.i += 1;
                let mut v = vec![];
                while !self.is("}") {
                    if self.eat("[") { let k = self.expr()?; self.need("]")?; self.need("=")?; v.push((Some(k), self.expr()?)) }
                    else if let (Tok::Id(n), Tok::Op("=")) = (self.t[self.i].0.clone(), &self.t[(self.i + 1).min(self.t.len() - 1)].0) { let line = self.line(); self.i += 2; v.push((Some(Ex { line, e: E::Str(text(n)) }), self.expr()?)) }
                    else { v.push((None, self.expr()?)) }
                    if !self.eat(",") && !self.eat(";") { break }
                }
                self.close("}", line)?;
                return Ok(Ex { line, e: E::Table(v) });
            }
            _ => return self.suffixed(),
        };
        self.i += 1;
        Ok(Ex { line, e })
    }
    fn expr(&mut self) -> Read<Ex> { self.above(0) }
    /// An expression whose operators bind more than this.
    fn above(&mut self, least: u8) -> Read<Ex> {
        self.deeper(|r| {
            let line = r.line();
            const UNARY: u8 = 12;
            let mut e = if r.eat("not") { Ex { line, e: E::Not(Box::new(r.above(UNARY)?)) } } else if r.eat("-") { Ex { line, e: E::Neg(Box::new(r.above(UNARY)?)) } } else if r.eat("#") { Ex { line, e: E::Len(Box::new(r.above(UNARY)?)) } } else { r.simple()? };
            for _ in 0..200 {
                let Tok::Op(o) = r.t[r.i].0 else { return Ok(e) };
                let (op, left, right) = match o {
                    "or" => (O::Or, 1, 1), "and" => (O::And, 2, 2), "<" => (O::Lt, 3, 3), ">" => (O::Gt, 3, 3), "<=" => (O::Le, 3, 3), ">=" => (O::Ge, 3, 3), "~=" => (O::Ne, 3, 3), "==" => (O::Eq, 3, 3),
                    ".." => (O::Cat, 9, 8), "+" => (O::Add, 10, 10), "-" => (O::Sub, 10, 10), "*" => (O::Mul, 11, 11), "/" => (O::Div, 11, 11), "//" => (O::Floor, 11, 11), "%" => (O::Mod, 11, 11), "^" => (O::Pow, 14, 13),
                    "&" | "|" | "<<" | ">>" => return bad(r.line(), format!("{o} is not offered here")),
                    _ => return Ok(e),
                };
                if left <= least { return Ok(e) }
                let line = r.line();
                r.i += 1;
                e = Ex { line, e: E::Bin(op, Box::new(e), Box::new(r.above(right)?)) };
            }
            bad(line, "this is too long: cut it in several lines")
        })
    }
}
fn read(src: &str) -> Read<Rc<Proto>> {
    let mut r = Reader { t: words(src)?, i: 0, nest: 0, fns: vec![Making { dots: true, ..Default::default() }] };
    let body = r.open_block()?;
    if r.t[r.i].0 != Tok::Eof { return bad(r.line(), format!("{} is not expected here", r.said())) }
    let m = r.fns.pop().unwrap();
    Ok(Rc::new(Proto { params: 0, dots: true, slots: m.slots, ups: vec![], body }))
}

// ---------------------------------------------------------------- running

/// An error: `value` is what `error` was given, `end` one that `pcall` lets through.
struct Er { line: usize, text: String, value: Option<Val>, end: bool }
type R<T> = Result<T, Box<Er>>;
fn er<T>(text: impl Into<String>) -> R<T> { Err(Box::new(Er { line: 0, text: text.into(), value: None, end: false })) }
fn over<T>(text: impl Into<String>) -> R<T> { Err(Box::new(Er { line: 0, text: text.into(), value: None, end: true })) }
/// An error is on the line of the innermost thing that failed.
trait At { fn at(self, line: usize) -> Self; }
impl<T> At for R<T> { fn at(self, line: usize) -> Self { self.map_err(|mut e| { if e.line == 0 { e.line = line } e }) } }

enum Slot { V(Val), Cell(u32) }
struct Closure { p: Rc<Proto>, ups: Rc<Vec<u32>> }
struct Frame { base: usize, ups: Rc<Vec<u32>>, dots: Vec<Val> }
enum Flow { Next, Break, Return(Vec<Val>) }
struct Lua<'a, 'b> {
    scene: Option<&'a mut Scene<'b>>, globals: u32, strings: u32,
    tables: Vec<Table>, funcs: Vec<Closure>, cells: Vec<Val>, stack: Vec<Slot>,
    things: usize, deep: u32, steps: u32, end: Instant, limit: Duration, rng: u64, stopped: bool,
}
const BASE: [&str; 14] = ["print", "type", "tostring", "tonumber", "pairs", "ipairs", "next", "select", "unpack", "error", "assert", "pcall", "setmetatable", "getmetatable"];
const MATH: [&str; 22] = ["math.abs", "math.ceil", "math.floor", "math.sqrt", "math.sin", "math.cos", "math.tan", "math.asin", "math.acos", "math.atan", "math.atan2", "math.exp", "math.log", "math.pow", "math.min", "math.max", "math.fmod", "math.modf", "math.random", "math.randomseed", "math.rad", "math.deg"];
const STRING: [&str; 14] = ["string.len", "string.sub", "string.upper", "string.lower", "string.rep", "string.reverse", "string.format", "string.byte", "string.char", "string.find", "string.match", "string.gmatch", "string.gsub", "string.gmatch_next"];
const TABLE: [&str; 5] = ["table.insert", "table.remove", "table.concat", "table.sort", "table.unpack"];

impl<'a, 'b> Lua<'a, 'b> {
    fn new(scene: Option<&'a mut Scene<'b>>, limit: Duration) -> Self {
        BYTES.with(|b| b.set(0));
        let mut l = Lua { scene, globals: 0, strings: 0, tables: vec![Table::default()], funcs: vec![], cells: vec![], stack: vec![], things: 0, deep: 0, steps: 0, end: Instant::now() + limit, limit, rng: 1, stopped: false };
        let lib = |l: &mut Self, name: &str, fns: Vec<(&str, Val)>| { let t = l.tables.len() as u32; let mut x = Table::default(); for (k, v) in fns { x.set(Val::Str(text(k)), v); } l.tables.push(x); l.tables[0].set(Val::Str(text(name)), Val::Table(t)); t };
        let short = |v: &[&'static str]| v.iter().map(|n| (n.split('.').nth(1).unwrap(), Val::Native(n))).collect::<Vec<_>>();
        let mut m = short(&MATH);
        m.extend([("pi", Val::Num(std::f64::consts::PI)), ("huge", Val::Num(f64::INFINITY))]);
        lib(&mut l, "math", m);
        lib(&mut l, "table", short(&TABLE));
        l.strings = lib(&mut l, "string", short(&STRING[..13]));
        lib(&mut l, "aninim", BUILT.iter().map(|n| (*n, Val::Native(n))).map(|(n, v)| if n == "print" { (n, Val::Native("print")) } else { (n, v) }).collect());
        for n in BASE { l.tables[0].set(Val::Str(text(n)), Val::Native(n)); }
        l
    }
    fn tick(&mut self) -> R<()> {
        self.steps = self.steps.wrapping_add(1);
        if self.steps & 127 == 0 {
            if Instant::now() > self.end { return over(format!("still running after {} seconds: stopped", self.limit.as_secs_f32())) }
            if BYTES.with(Cell::get) > MAX_BYTES || self.things > MAX_THINGS { return over("this uses too much memory: stopped") }
        }
        Ok(())
    }
    fn thing(&mut self) -> R<()> { self.things += 1; if self.things > MAX_THINGS { return over("this uses too much memory: stopped") } Ok(()) }
    fn string(&self, s: String) -> R<Val> { if s.len() > MAX_TEXT { return er("this text is too long") } if BYTES.with(Cell::get) > MAX_BYTES { return over("this uses too much memory: stopped") } Ok(Val::Str(text(s))) }
    fn table(&mut self, t: Table) -> R<Val> { self.things += t.arr.len(); self.thing()?; self.tables.push(t); Ok(Val::Table(self.tables.len() as u32 - 1)) }
    fn array(&mut self, arr: Vec<Val>) -> R<Val> { self.table(Table { arr, ..Default::default() }) }

    fn index(&mut self, t: &Val, k: &Val) -> R<Val> {
        let mut t = t.clone();
        for _ in 0..100 {
            let i = match &t { Val::Table(i) => *i, Val::Str(_) => self.strings, _ => return er(match k { Val::Str(s) => format!("{} is asked of {}", s.0, what(&t)), _ => format!("an item is asked of {}", what(&t)) }) };
            let v = self.tables[i as usize].get(k);
            if !v.nil() { return Ok(v) }
            let Some(m) = self.tables[i as usize].meta else { return Ok(Val::Nil) };
            match self.tables[m as usize].get(&Val::Str(text("__index"))) {
                Val::Nil => return Ok(Val::Nil),
                f @ (Val::Func(_) | Val::Native(_)) => return Ok(self.call(&f, vec![t, k.clone()])?.into_iter().next().unwrap_or(Val::Nil)),
                x => t = x,
            }
        }
        er("__index goes round in circles")
    }
    fn store(&mut self, t: &Val, k: Val, v: Val) -> R<()> {
        let Val::Table(i) = t else { return er(format!("nothing can be stored in {}", what(t))) };
        if k.key().is_none() { return er(format!("{} cannot be a key", k.show())) }
        let n = self.tables[*i as usize].set(k, v);
        if n > 0 { self.thing()? }
        Ok(())
    }
    fn slot(&self, i: usize) -> Val { match &self.stack[i] { Slot::V(v) => v.clone(), Slot::Cell(c) => self.cells[*c as usize].clone() } }
    fn closure(&mut self, p: &Rc<Proto>, f: &Frame) -> R<Val> {
        let mut ups = Vec::with_capacity(p.ups.len());
        for (own, i) in &p.ups {
            ups.push(if !own { f.ups[*i] } else {
                let at = f.base + i;
                match &mut self.stack[at] {
                    Slot::Cell(c) => *c,
                    // A local a function holds on to moves where it outlives its block.
                    Slot::V(v) => { let v = std::mem::replace(v, Val::Nil); self.cells.push(v); let c = self.cells.len() as u32 - 1; self.stack[at] = Slot::Cell(c); self.thing()?; c }
                }
            });
        }
        self.thing()?;
        self.funcs.push(Closure { p: p.clone(), ups: Rc::new(ups) });
        Ok(Val::Func(self.funcs.len() as u32 - 1))
    }
    fn call(&mut self, f: &Val, mut args: Vec<Val>) -> R<Vec<Val>> {
        self.tick()?;
        let i = match f { Val::Func(i) => *i, Val::Native(n) => return self.native(n, args), _ => return er(format!("{} is called like a function", what(f))) };
        self.deep += 1;
        if self.deep > MAX_DEEP { return over("a function calls itself too many times") }
        let c = &self.funcs[i as usize];
        let (p, ups) = (c.p.clone(), c.ups.clone());
        let base = self.stack.len();
        let dots = if p.dots && args.len() > p.params { args.split_off(p.params) } else { vec![] };
        args.resize(p.params, Val::Nil);
        self.stack.extend(args.into_iter().map(Slot::V));
        self.stack.resize_with(base + p.slots, || Slot::V(Val::Nil));
        let r = self.block(&p.body, &Frame { base, ups, dots });
        self.stack.truncate(base);
        self.deep -= 1;
        Ok(match r? { Flow::Return(v) => v, _ => vec![] })
    }
    fn many(&mut self, es: &[Ex], f: &Frame) -> R<Vec<Val>> {
        let mut v = Vec::with_capacity(es.len());
        for (i, e) in es.iter().enumerate() { if i + 1 == es.len() { v.extend(self.all(e, f)?) } else { v.push(self.eval(e, f)?) } }
        Ok(v)
    }
    /// Every value of an expression: a call and `...` may have several.
    fn all(&mut self, e: &Ex, f: &Frame) -> R<Vec<Val>> {
        match &e.e {
            E::Dots => Ok(f.dots.clone()),
            E::Call(g, a) => { let g = self.eval(g, f)?; let a = self.many(a, f)?; self.call(&g, a).at(e.line) }
            E::Method(t, n, a) => { let t = self.eval(t, f)?; let g = self.index(&t, &Val::Str(n.clone())).at(e.line)?; let mut v = vec![t]; v.extend(self.many(a, f)?); if g.nil() { return er(format!("there is no {} here", n.0)).at(e.line) } self.call(&g, v).at(e.line) }
            _ => Ok(vec![self.eval(e, f)?]),
        }
    }
    fn eval(&mut self, e: &Ex, f: &Frame) -> R<Val> {
        self.deep += 1;
        if self.deep > MAX_DEEP { return over("a function calls itself too many times").at(e.line) }
        let r = self.value(e, f).at(e.line);
        self.deep -= 1;
        r
    }
    fn value(&mut self, e: &Ex, f: &Frame) -> R<Val> {
        Ok(match &e.e {
            E::Nil => Val::Nil, E::Bool(b) => Val::Bool(*b), E::Num(n) => Val::Num(*n), E::Str(s) => Val::Str(s.clone()),
            E::Local(i) => self.slot(f.base + i), E::Up(i) => self.cells[f.ups[*i] as usize].clone(),
            E::Global(n) => self.tables[self.globals as usize].get(&Val::Str(n.clone())),
            E::One(e) => self.eval(e, f)?,
            E::Dots | E::Call(..) | E::Method(..) => self.all(e, f)?.into_iter().next().unwrap_or(Val::Nil),
            E::Index(t, k) => {
                let t2 = self.eval(t, f)?;
                let k = self.eval(k, f)?;
                match (&t2, &t.e) {
                    (Val::Nil, E::Global(n)) => return er(if matches!(&*n.0, "io" | "os" | "debug" | "package" | "coroutine") { format!("{} is not offered to addons", n.0) } else { format!("{} is not known here", n.0) }),
                    _ => self.index(&t2, &k)?,
                }
            }
            E::Func(p) => self.closure(p, f)?,
            E::Not(e) => Val::Bool(!self.eval(e, f)?.truth()),
            E::Neg(e) => { let v = self.eval(e, f)?; match v.num() { Some(n) => Val::Num(-n), None => return er(format!("- before {}", what(&v))) } }
            E::Len(e) => match self.eval(e, f)? { Val::Table(t) => Val::Num(self.tables[t as usize].arr.len() as f64), Val::Str(s) => Val::Num(s.0.chars().count() as f64), v => return er(format!("# before {}", what(&v))) },
            E::Table(items) => {
                let mut t = Table::default();
                let mut n = 0.0;
                for (i, (k, v)) in items.iter().enumerate() {
                    match k {
                        Some(k) => { let k = self.eval(k, f)?; if k.key().is_none() { return er(format!("{} cannot be a key", k.show())) } let v = self.eval(v, f)?; self.things += t.set(k, v) }
                        None => { let v = if i + 1 == items.len() { self.all(v, f)? } else { vec![self.eval(v, f)?] }; for v in v { n += 1.0; self.things += t.set(Val::Num(n), v) } }
                    }
                }
                self.thing()?;
                self.tables.push(t);
                Val::Table(self.tables.len() as u32 - 1)
            }
            E::Bin(O::And, a, b) => { let a = self.eval(a, f)?; if a.truth() { self.eval(b, f)? } else { a } }
            E::Bin(O::Or, a, b) => { let a = self.eval(a, f)?; if a.truth() { a } else { self.eval(b, f)? } }
            E::Bin(o, a, b) => {
                let (a, b) = (self.eval(a, f)?, self.eval(b, f)?);
                match o {
                    O::Eq => Val::Bool(a.same(&b)), O::Ne => Val::Bool(!a.same(&b)),
                    O::Lt => Val::Bool(less(&a, &b)?), O::Gt => Val::Bool(less(&b, &a)?), O::Le => Val::Bool(under(&a, &b)?), O::Ge => Val::Bool(under(&b, &a)?),
                    O::Cat => match (&a, &b) { (Val::Num(_) | Val::Str(_), Val::Num(_) | Val::Str(_)) => { let mut s = a.show(); s += &b.show(); self.string(s)? } _ => return er(format!("{} .. {}: text or numbers expected", what(&a), what(&b))) },
                    _ => {
                        let (Some(x), Some(y)) = (a.num(), b.num()) else { return er(format!("a calculation between {} and {}", what(&a), what(&b))) };
                        Val::Num(match o { O::Add => x + y, O::Sub => x - y, O::Mul => x * y, O::Div => x / y, O::Floor => (x / y).floor(), O::Mod => { let r = x % y; if r != 0.0 && (r < 0.0) != (y < 0.0) { r + y } else { r } } _ => x.powf(y) })
                    }
                }
            }
        })
    }
    fn block(&mut self, b: &Block, f: &Frame) -> R<Flow> {
        for s in b { match self.exec(s, f).at(s.line)? { Flow::Next => {} x => return Ok(x) } }
        Ok(Flow::Next)
    }
    fn exec(&mut self, s: &St, f: &Frame) -> R<Flow> {
        match &s.s {
            S::Local(slot, n, es) => {
                if *n == 1 && es.len() == 1 { let v = self.eval(&es[0], f)?; self.stack[f.base + slot] = Slot::V(v); return Ok(Flow::Next) }
                let mut v = self.many(es, f)?.into_iter();
                for i in 0..*n { self.stack[f.base + slot + i] = Slot::V(v.next().unwrap_or(Val::Nil)) }
            }
            S::Assign(to, es) => {
                if to.len() == 1 && es.len() == 1 {
                    if let E::Index(t, k) = &to[0].e { let (t, k) = (self.eval(t, f)?, self.eval(k, f)?); let v = self.eval(&es[0], f)?; self.store(&t, k, v)?; return Ok(Flow::Next) }
                    let v = self.eval(&es[0], f)?;
                    self.put(&to[0], v, f)?;
                } else {
                    // Where they go is worked out before anything changes.
                    let mut places = vec![];
                    for e in to { places.push(if let E::Index(t, k) = &e.e { Some((self.eval(t, f)?, self.eval(k, f)?)) } else { None }) }
                    let mut v = self.many(es, f)?.into_iter();
                    for (e, at) in to.iter().zip(places) { let v = v.next().unwrap_or(Val::Nil); match at { Some((t, k)) => self.store(&t, k, v)?, None => self.put(e, v, f)? } }
                }
            }
            S::Do(e) => { self.all(e, f)?; }
            S::Block(b) => return self.block(b, f),
            S::If(arms, other) => { for (c, b) in arms { if self.eval(c, f)?.truth() { return self.block(b, f) } } return self.block(other, f) }
            S::While(c, b) => while self.eval(c, f)?.truth() { self.tick()?; match self.block(b, f)? { Flow::Next => {} Flow::Break => break, x => return Ok(x) } },
            S::Repeat(b, c) => loop { self.tick()?; match self.block(b, f)? { Flow::Next => {} Flow::Break => break, x => return Ok(x) } if self.eval(c, f)?.truth() { break } },
            S::Count(slot, r, b) => {
                let mut v = [0.0; 3];
                for (v, e) in v.iter_mut().zip(r.iter()) { let x = self.eval(e, f)?; *v = match x.num() { Some(n) => n, None => return er(format!("for: a number expected, {} found", what(&x))) } }
                let [a, z, by] = v;
                if by == 0.0 { return er("for: the step is 0") }
                // Counted rather than added up, so that 0.1 ten times ends where it should.
                let mut i = 0.0;
                loop {
                    let x = a + i * by;
                    if !(if by > 0.0 { x <= z } else { x >= z }) { break }
                    self.tick()?;
                    self.stack[f.base + slot] = Slot::V(Val::Num(x));
                    match self.block(b, f)? { Flow::Next => {} Flow::Break => break, x => return Ok(x) }
                    i += 1.0;
                }
            }
            S::Each(slot, n, es, b) => {
                let mut v = self.many(es, f)?.into_iter();
                let (g, t, mut at) = (v.next().unwrap_or(Val::Nil), v.next().unwrap_or(Val::Nil), v.next().unwrap_or(Val::Nil));
                if matches!(g, Val::Table(_)) { return er("for … in: write pairs(…) or ipairs(…) around the table") }
                loop {
                    let mut v = self.call(&g, vec![t.clone(), at])?.into_iter();
                    at = v.next().unwrap_or(Val::Nil);
                    if at.nil() { break }
                    self.stack[f.base + slot] = Slot::V(at.clone());
                    for i in 1..*n { self.stack[f.base + slot + i] = Slot::V(v.next().unwrap_or(Val::Nil)) }
                    match self.block(b, f)? { Flow::Next => {} Flow::Break => break, x => return Ok(x) }
                }
            }
            S::Func(slot, p) => {
                self.stack[f.base + slot] = Slot::V(Val::Nil);
                let g = self.closure(p, f)?;
                self.set_slot(f.base + slot, g);
            }
            S::Return(es) => return Ok(Flow::Return(self.many(es, f)?)),
            S::Break => return Ok(Flow::Break),
        }
        Ok(Flow::Next)
    }
    fn set_slot(&mut self, i: usize, v: Val) { match &mut self.stack[i] { Slot::V(x) => *x = v, Slot::Cell(c) => self.cells[*c as usize] = v } }
    fn put(&mut self, to: &Ex, v: Val, f: &Frame) -> R<()> {
        match &to.e {
            E::Local(i) => self.set_slot(f.base + i, v),
            E::Up(i) => self.cells[f.ups[*i] as usize] = v,
            E::Global(n) => self.store(&Val::Table(self.globals), Val::Str(n.clone()), v)?,
            _ => {}
        }
        Ok(())
    }

    // ------------------------------------------------------------ what it offers

    fn native(&mut self, n: &'static str, a: Vec<Val>) -> R<Vec<Val>> {
        let any = |i: usize| a.get(i).cloned().unwrap_or(Val::Nil);
        let num = |i: usize| match a.get(i) { Some(v) => v.num().ok_or(()).or_else(|_| er(format!("{n}: a number expected, {} found", what(v)))), None => er(format!("{n}: a number is missing")) };
        let opt = |i: usize, or: f64| if any(i).nil() { Ok(or) } else { num(i) };
        let words = |i: usize| match a.get(i) { Some(v @ (Val::Str(_) | Val::Num(_))) => Ok(v.show()), Some(v) => er(format!("{n}: text expected, {} found", what(v))), None => er(format!("{n}: text is missing")) };
        let tab = |i: usize| match a.get(i) { Some(Val::Table(t)) => Ok(*t as usize), v => er(format!("{n}: a table expected, {} found", what(v.unwrap_or(&Val::Nil)))) };
        // A place in a text or a table; a negative one counts from the end.
        let from = |x: f64, len: usize| if x < 0.0 { (len as f64 + x + 1.0).max(1.0) } else { x.max(1.0) };
        let one = |v: Val| Ok(vec![v]);
        match n {
            "print" => { let s = a.iter().map(Val::show).collect::<Vec<_>>().join("\t"); if let Some(x) = &mut self.scene { x.say(&s) } return Ok(vec![]) }
            "type" => return one(Val::Str(text(any(0).kind()))),
            "tostring" => return one(self.string(any(0).show())?),
            "tonumber" => return one(match a.get(1).and_then(Val::num) {
                Some(b) if (2.0..=36.0).contains(&b) => i64::from_str_radix(words(0)?.trim(), b as u32).map_or(Val::Nil, |n| Val::Num(n as f64)),
                _ => any(0).num().map_or(Val::Nil, Val::Num),
            }),
            "pairs" => { tab(0)?; return Ok(vec![Val::Native("next"), any(0), Val::Nil]) }
            "ipairs" => { tab(0)?; return Ok(vec![Val::Native("ipairs_next"), any(0), Val::Num(0.0)]) }
            "ipairs_next" => { let i = num(1)? + 1.0; let v = self.index(&a[0], &Val::Num(i))?; return Ok(if v.nil() { vec![v] } else { vec![Val::Num(i), v] }) }
            "next" => return match self.tables[tab(0)?].next(&any(1)) { Some(Some((k, v))) => Ok(vec![k, v]), Some(None) => one(Val::Nil), None => er("next: this key is not in the table") },
            "select" => {
                if matches!(a.first(), Some(Val::Str(s)) if s.0 == "#") { return one(Val::Num(a.len() as f64 - 1.0)) }
                let i = from(num(0)?, a.len() - 1) as usize;
                return Ok(a.into_iter().skip(i).collect());
            }
            "unpack" | "table.unpack" => {
                let t = tab(0)?;
                let (x, y) = (opt(1, 1.0)?, opt(2, self.tables[t].arr.len() as f64)?);
                if y - x > 100_000.0 { return er("unpack: too many values") }
                let mut v = vec![];
                let mut i = x;
                while i <= y { v.push(self.tables[t].get(&Val::Num(i))); i += 1.0 }
                return Ok(v);
            }
            "error" => { let v = any(0); return Err(Box::new(Er { line: 0, text: if let Val::Table(_) = v { "error".into() } else { v.show() }, value: Some(v), end: false })) }
            "assert" => return if any(0).truth() { Ok(a) } else { er(if a.len() > 1 { any(1).show() } else { "assert: this is not true".into() }) },
            "stop" => { self.stopped = true; return over(words(0)?) }
            "pcall" => {
                let f = any(0);
                let (deep, size) = (self.deep, self.stack.len());
                return match self.call(&f, a.into_iter().skip(1).collect()) {
                    Ok(mut v) => { v.insert(0, Val::Bool(true)); Ok(v) }
                    Err(e) if e.end => Err(e),
                    Err(e) => { self.deep = deep; self.stack.truncate(size); let v = match e.value { Some(v) => v, None => self.string(e.text)? }; Ok(vec![Val::Bool(false), v]) }
                };
            }
            "setmetatable" => { let t = tab(0)?; self.tables[t].meta = if any(1).nil() { None } else { Some(tab(1)? as u32) }; return one(any(0)) }
            "getmetatable" => return one(match &any(0) { Val::Table(t) => self.tables[*t as usize].meta.map_or(Val::Nil, Val::Table), _ => Val::Nil }),

            "table.insert" => {
                let t = tab(0)?;
                let len = self.tables[t].arr.len();
                if a.len() < 3 { let v = a.get(1).cloned().unwrap_or(Val::Nil); self.store(&a[0], Val::Num(len as f64 + 1.0), v)?; return Ok(vec![]) }
                let p = num(1)?;
                if !(1.0..=len as f64 + 1.0).contains(&p) || p != p.trunc() { return er(format!("table.insert: there is no place {} in {len} items", shown(p))) }
                if any(2).nil() { return er("table.insert: nil cannot be put between items") }
                self.steps = self.steps.wrapping_add((len / 64) as u32 & !127);
                self.thing()?;
                self.tables[t].arr.insert(p as usize - 1, any(2));
                return Ok(vec![]);
            }
            "table.remove" => {
                let t = tab(0)?;
                let len = self.tables[t].arr.len();
                let p = opt(1, len as f64)?;
                if !(1.0..=len as f64).contains(&p) || p != p.trunc() { return one(Val::Nil) }
                self.things = self.things.saturating_sub(1);
                let v = self.tables[t].arr.remove(p as usize - 1);
                while self.tables[t].arr.last().is_some_and(Val::nil) { self.tables[t].arr.pop(); }
                return one(v);
            }
            "table.concat" => {
                let t = tab(0)?;
                let by = if any(1).nil() { String::new() } else { words(1)? };
                let (x, y) = (opt(2, 1.0)?, opt(3, self.tables[t].arr.len() as f64)?);
                let (mut s, mut i) = (String::new(), x);
                while i <= y {
                    if i > x { s += &by }
                    match self.tables[t].get(&Val::Num(i)) { v @ (Val::Str(_) | Val::Num(_)) => s += &v.show(), v => return er(format!("table.concat: item {} is {}", shown(i), what(&v))) }
                    if s.len() > MAX_TEXT { break }
                    i += 1.0;
                }
                return one(self.string(s)?);
            }
            "table.sort" => {
                let t = tab(0)?;
                let f = any(1);
                // By merging: whatever the function answers, it ends.
                let mut v = self.tables[t].arr.clone();
                let mut w = 1;
                while w < v.len() {
                    let mut out = Vec::with_capacity(v.len());
                    for c in v.chunks(w * 2) {
                        let (x, y) = c.split_at(w.min(c.len()));
                        let (mut i, mut j) = (0, 0);
                        while i < x.len() && j < y.len() {
                            self.tick()?;
                            let second = if f.nil() { less(&y[j], &x[i])? } else { self.call(&f, vec![y[j].clone(), x[i].clone()])?.first().is_some_and(Val::truth) };
                            if second { out.push(y[j].clone()); j += 1 } else { out.push(x[i].clone()); i += 1 }
                        }
                        out.extend_from_slice(&x[i..]);
                        out.extend_from_slice(&y[j..]);
                    }
                    v = out;
                    w *= 2;
                }
                self.tables[t].arr = v;
                return Ok(vec![]);
            }

            "math.random" => {
                self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let r = crate::script::hash(self.rng);
                let (x, y) = match a.len() { 0 => return one(Val::Num(r)), 1 => (1.0, num(0)?), _ => (num(0)?, num(1)?) };
                if x > y { return er("math.random: nothing to choose from") }
                return one(Val::Num((x + (r * (y - x + 1.0)).floor()).min(y)));
            }
            "math.randomseed" => { self.rng = opt(0, 0.0)?.to_bits() ^ 0x9e37_79b9_7f4a_7c15; return Ok(vec![]) }
            "math.modf" => { let x = num(0)?; return Ok(vec![Val::Num(x.trunc()), Val::Num(if x.is_infinite() { 0.0 } else { x.fract() })]) }
            "math.min" | "math.max" => { let mut b = num(0)?; for i in 1..a.len() { let x = num(i)?; if if n == "math.min" { x < b } else { x > b } { b = x } } return one(Val::Num(b)) }
            _ => {}
        }
        if let Some(m) = n.strip_prefix("math.") {
            let x = num(0)?;
            return one(Val::Num(match m {
                "abs" => x.abs(), "ceil" => x.ceil(), "floor" => x.floor(), "sqrt" => x.sqrt(), "sin" => x.sin(), "cos" => x.cos(), "tan" => x.tan(), "asin" => x.asin(), "acos" => x.acos(),
                "atan" => x.atan2(opt(1, 1.0)?), "atan2" => x.atan2(num(1)?), "exp" => x.exp(), "log" => if a.len() > 1 { x.ln() / num(1)?.ln() } else { x.ln() },
                "pow" => x.powf(num(1)?), "fmod" => x % num(1)?, "rad" => x.to_radians(), _ => x.to_degrees(),
            }));
        }
        if let Some(m) = n.strip_prefix("string.") {
            if m == "char" { let mut s = String::new(); for i in 0..a.len() { s.push(char::from_u32(num(i)? as u32).unwrap_or('?')) } return one(self.string(s)?) }
            if m == "gmatch_next" { return self.gmatch_next(tab(0)?) }
            let s = words(0)?;
            let made = match m {
                "len" => return one(Val::Num(s.chars().count() as f64)),
                "upper" => s.to_uppercase(), "lower" => s.to_lowercase(), "reverse" => s.chars().rev().collect(),
                "rep" => { let k = num(1)?.max(0.0); let by = if any(2).nil() { String::new() } else { words(2)? }; if k * (s.len() + by.len()) as f64 > MAX_TEXT as f64 { return er("string.rep: this text is too long") } let mut r = format!("{s}{by}").repeat(k as usize); r.truncate(r.len().saturating_sub(by.len())); r }
                "sub" | "byte" => {
                    let c: Vec<char> = s.chars().collect();
                    let x = from(opt(1, 1.0)?, c.len()) as usize;
                    let y = opt(2, if m == "sub" { -1.0 } else { x as f64 })?;
                    let y = if y < 0.0 { (c.len() as f64 + y + 1.0).max(0.0) as usize } else { (y as usize).min(c.len()) };
                    let c = if x <= y { &c[x - 1..y] } else { &[] };
                    if m == "byte" { return Ok(c.iter().take(10_000).map(|c| Val::Num(*c as u32 as f64)).collect()) }
                    c.iter().collect()
                }
                "format" => format(&s, &a[1..])?,
                "find" | "match" => {
                    let (c, p): (Vec<char>, Vec<char>) = (s.chars().collect(), words(1)?.chars().collect());
                    let x = from(opt(2, 1.0)?, c.len()) as usize - 1;
                    if x > c.len() { return one(Val::Nil) }
                    if m == "find" && any(3).truth() {
                        let i = (x..=c.len().saturating_sub(p.len())).find(|i| c[*i..].starts_with(&p));
                        return Ok(i.map_or(vec![Val::Nil], |i| vec![Val::Num(i as f64 + 1.0), Val::Num((i + p.len()) as f64)]));
                    }
                    let Some((i, j, caps)) = search(&c, &p, x)? else { return one(Val::Nil) };
                    let mut v = if m == "find" { vec![Val::Num(i as f64 + 1.0), Val::Num(j as f64)] } else { vec![] };
                    if m == "match" || !caps.is_empty() { v.extend(self.caps(&c, i, j, &caps)?) }
                    return Ok(v);
                }
                // Its state is a table: the text, the pattern, and where it is.
                "gmatch" => { let p = words(1)?; let (s, p) = (self.string(s)?, self.string(p)?); let t = self.array(vec![s, p, Val::Num(0.0)])?; return Ok(vec![Val::Native("string.gmatch_next"), t]) }
                _ => return self.gsub(&s, &words(1)?, &any(2), opt(3, f64::INFINITY)?),
            };
            return one(self.string(made)?);
        }
        // The scene.
        let mut v = vec![];
        for x in &a { v.push(self.give(x, 0)?) }
        let Some(scene) = &mut self.scene else { return er(format!("aninim.{n} works inside the function of a command only")) };
        let r = scene.call(n, v).or_else(er)?;
        let r = self.take(r)?;
        one(r)
    }
    fn give(&self, v: &Val, deep: u32) -> R<V> {
        Ok(match v {
            Val::Nil => V::Null, Val::Bool(b) => V::Bool(*b), Val::Num(n) => V::Num(*n), Val::Str(s) => V::Str(s.0.as_str().into()), Val::Layer(i) => V::Layer(*i), Val::Effect(i) => V::Effect(*i),
            Val::Table(t) if deep < 8 => V::List(self.tables[*t as usize].arr.iter().map(|x| self.give(x, deep + 1)).collect::<R<_>>()?),
            _ => return er(format!("{} cannot be given here", what(v))),
        })
    }
    fn take(&mut self, v: V) -> R<Val> {
        Ok(match v {
            V::Null => Val::Nil, V::Bool(b) => Val::Bool(b), V::Num(n) => Val::Num(n), V::Str(s) => self.string(s.to_string())?, V::Layer(i) => Val::Layer(i), V::Effect(i) => Val::Effect(i),
            V::List(l) => { let l = l.into_iter().map(|x| self.take(x)).collect::<R<Vec<_>>>()?; self.array(l)? }
        })
    }
    fn caps(&self, c: &[char], i: usize, j: usize, caps: &[(usize, usize)]) -> R<Vec<Val>> {
        if caps.is_empty() { return Ok(vec![self.string(c[i..j].iter().collect())?]) }
        caps.iter().map(|(a, b)| if *b == PLACE { Ok(Val::Num(*a as f64 + 1.0)) } else { self.string(c[*a..*b].iter().collect()) }).collect()
    }
    fn gmatch_next(&mut self, t: usize) -> R<Vec<Val>> {
        let get = |i: usize| self.tables[t].arr.get(i).cloned().unwrap_or(Val::Nil);
        let (c, p): (Vec<char>, Vec<char>) = (get(0).show().chars().collect(), get(1).show().chars().collect());
        let at = get(2).num().unwrap_or(0.0) as usize;
        if at > c.len() { return Ok(vec![Val::Nil]) }
        let Some((i, j, caps)) = search(&c, &p, at)? else { return Ok(vec![Val::Nil]) };
        self.tables[t].arr[2] = Val::Num(if j > i { j } else { j + 1 } as f64);
        self.caps(&c, i, j, &caps)
    }
    fn gsub(&mut self, s: &str, p: &str, by: &Val, most: f64) -> R<Vec<Val>> {
        let (c, p): (Vec<char>, Vec<char>) = (s.chars().collect(), p.chars().collect());
        let (mut out, mut at, mut n) = (String::new(), 0, 0.0);
        while n < most && at <= c.len() {
            self.tick()?;
            let Some((i, j, caps)) = search(&c, &p, at)? else { break };
            n += 1.0;
            out.extend(&c[at..i]);
            let whole: String = c[i..j].iter().collect();
            let caps = self.caps(&c, i, j, &caps)?;
            let new = match by {
                Val::Str(_) | Val::Num(_) => {
                    let (r, mut t) = (by.show(), String::new());
                    let mut k = r.chars();
                    while let Some(x) = k.next() {
                        if x != '%' { t.push(x); continue }
                        match k.next() { Some('0') => t += &whole, Some(d) if d.is_ascii_digit() => match caps.get(d as usize - '1' as usize) { Some(v) => t += &v.show(), None => return er(format!("string.gsub: there is no %{d}")) }, Some(x) => t.push(x), None => return er("string.gsub: % at the end") }
                    }
                    Some(t)
                }
                _ => { let v = if let Val::Table(_) = by { self.index(by, &caps[0])? } else { self.call(by, caps)?.into_iter().next().unwrap_or(Val::Nil) }; match v { Val::Nil | Val::Bool(false) => None, v => Some(v.show()) } }
            };
            out += &new.unwrap_or(whole);
            if out.len() > MAX_TEXT { return er("this text is too long") }
            if j > i { at = j } else { if i < c.len() { out.push(c[i]) } at = i + 1 }
            if p.first() == Some(&'^') { break }
        }
        out.extend(c.get(at.min(c.len())..).unwrap_or(&[]));
        Ok(vec![self.string(out)?, Val::Num(n)])
    }
    /// A table as data, for the description of the addon.
    fn json(&self, v: &Val, key: &str, deep: u32) -> Result<serde_json::Value, String> {
        use serde_json::{json, Value};
        Ok(match v {
            Val::Nil => Value::Null, Val::Bool(b) => json!(b), Val::Str(s) => json!(s.0),
            Val::Num(n) => if *n == n.trunc() && n.abs() < 1e15 { json!(*n as i64) } else { json!(n) },
            Val::Table(_) if deep > 8 => return Err(format!("{key}: tables too deep")),
            Val::Table(t) => {
                let t = &self.tables[*t as usize];
                // An empty table may be a list or a set of names: only `reach` is the second.
                if t.list.iter().all(|e| e.1.nil()) && key != "reach" { return t.arr.iter().map(|x| self.json(x, key, deep + 1)).collect() }
                if !t.arr.is_empty() { return Err(format!("{key}: a list with names in it")) }
                let mut m = serde_json::Map::new();
                for (k, v) in &t.list { let Key::Str(k) = k else { return Err(format!("{key}: names expected")) }; if !v.nil() { m.insert(k.0.clone(), self.json(v, &k.0, deep + 1)?); } }
                Value::Object(m)
            }
            _ => return Err(format!("{key}: {} is not expected here", what(v))),
        })
    }
}
fn what(v: &Val) -> String { match v { Val::Nil => "nothing (nil)".into(), Val::Str(_) => "a text".into(), Val::Effect(_) => "an effect".into(), v => format!("a {}", v.kind()) } }
fn less(a: &Val, b: &Val) -> R<bool> { match (a, b) { (Val::Num(a), Val::Num(b)) => Ok(a < b), (Val::Str(a), Val::Str(b)) => Ok(a.0 < b.0), _ => er(format!("{} cannot be compared with {}", what(a), what(b))) } }
fn under(a: &Val, b: &Val) -> R<bool> { match (a, b) { (Val::Num(a), Val::Num(b)) => Ok(a <= b), (Val::Str(a), Val::Str(b)) => Ok(a.0 <= b.0), _ => less(a, b) } }

fn format(f: &str, a: &[Val]) -> R<String> {
    let c: Vec<char> = f.chars().collect();
    let (mut out, mut i, mut k) = (String::new(), 0, 0);
    while i < c.len() {
        if c[i] != '%' { out.push(c[i]); i += 1; continue }
        i += 1;
        if c.get(i) == Some(&'%') { out.push('%'); i += 1; continue }
        let s = i;
        while c.get(i).is_some_and(|x| "-+ 0#".contains(*x)) { i += 1 }
        let flag = |x: char| c[s..i].contains(&x);
        let digits = |i: &mut usize| { let s = *i; while c.get(*i).is_some_and(char::is_ascii_digit) { *i += 1 } c[s..*i].iter().collect::<String>().parse::<usize>().ok() };
        let (left, zero, plus) = (flag('-'), flag('0'), flag('+'));
        let wide = digits(&mut i).unwrap_or(0);
        let mut fine = None;
        if c.get(i) == Some(&'.') { i += 1; fine = Some(digits(&mut i).unwrap_or(0)) }
        if wide > 99 || fine.is_some_and(|f| f > 99) { return er("string.format: 99 characters at most") }
        let Some(kind) = c.get(i) else { return er("string.format: % at the end") };
        i += 1;
        let Some(v) = a.get(k) else { return er(format!("string.format: value {} is missing", k + 1)) };
        k += 1;
        let num = || v.num().map_or_else(|| er(format!("string.format: a number expected, {} found", what(v))), Ok);
        let mut t = match kind {
            'd' | 'i' => { let n = num()?; if n != n.trunc() { return er(format!("string.format: %d takes a whole number, {} found", shown(n))) } format!("{n:.0}") }
            'f' => format!("{:.*}", fine.unwrap_or(6), num()?),
            'e' => format!("{:.*e}", fine.unwrap_or(6), num()?),
            'g' => { let n = num()?; let r: f64 = format!("{:.*e}", fine.unwrap_or(6).max(1) - 1, n).parse().unwrap_or(n); shown(r) }
            'x' => format!("{:x}", num()? as i64), 'X' => format!("{:X}", num()? as i64), 'c' => char::from_u32(num()? as u32).unwrap_or('?').to_string(),
            's' => { let s = v.show(); match fine { Some(f) => s.chars().take(f).collect(), None => s } }
            'q' => format!("{:?}", v.show()),
            x => return er(format!("string.format: %{x} is not known")),
        };
        if plus && "dif".contains(*kind) && !t.starts_with('-') { t.insert(0, '+') }
        let pad = wide.saturating_sub(t.chars().count());
        if left { t += &" ".repeat(pad) } else if zero && *kind != 's' { let at = t.starts_with(['-', '+']) as usize; t.insert_str(at, &"0".repeat(pad)) } else { t.insert_str(0, &" ".repeat(pad)) }
        out += &t;
        if out.len() > MAX_TEXT { return er("this text is too long") }
    }
    Ok(out)
}

// ---------------------------------------------------------------- patterns

const OPEN: usize = usize::MAX;
/// `()`: the capture is a place, not a text.
const PLACE: usize = usize::MAX - 1;
type Caps = Vec<(usize, usize)>;
struct Match<'a> { s: &'a [char], p: &'a [char], caps: Caps, left: u32, deep: u32 }
/// The first match from a place on: where it starts, where it ends, its captures.
fn search(s: &[char], p: &[char], from: usize) -> R<Option<(usize, usize, Caps)>> {
    let tied = p.first() == Some(&'^');
    let mut m = Match { s, p: if tied { &p[1..] } else { p }, caps: vec![], left: 2_000_000, deep: 0 };
    for i in from..=s.len() {
        m.caps.clear();
        if let Some(j) = m.go(i, 0)? {
            if m.caps.iter().any(|c| c.1 == OPEN) { return er("this pattern has a ( that is never closed") }
            return Ok(Some((i, j, m.caps)));
        }
        if tied { break }
    }
    Ok(None)
}
fn class(c: char, k: char) -> bool {
    let r = match k.to_ascii_lowercase() { 'a' => c.is_alphabetic(), 'd' => c.is_ascii_digit(), 'l' => c.is_lowercase(), 'u' => c.is_uppercase(), 's' => c.is_whitespace(), 'w' => c.is_alphanumeric(), 'p' => c.is_ascii_punctuation(), 'c' => c.is_control(), 'x' => c.is_ascii_hexdigit(), _ => return c == k };
    r != k.is_ascii_uppercase()
}
impl Match<'_> {
    /// Where the single character pattern at `p` ends.
    fn single(&self, p: usize) -> R<usize> {
        match self.p[p] {
            '%' => if p + 1 < self.p.len() { Ok(p + 2) } else { er("this pattern ends with %") },
            '[' => {
                let mut k = p + 1;
                if self.p.get(k) == Some(&'^') { k += 1 }
                let first = k;
                loop { match self.p.get(k) { None => return er("this pattern has a [ that is never closed"), Some(']') if k > first => return Ok(k + 1), Some('%') => k += 2, _ => k += 1 } }
            }
            _ => Ok(p + 1),
        }
    }
    fn fits(&self, i: usize, p: usize, e: usize) -> bool {
        let Some(&c) = self.s.get(i) else { return false };
        match self.p[p] {
            '.' => true, '%' => class(c, self.p[p + 1]),
            '[' => {
                let (mut k, no) = if self.p[p + 1] == '^' { (p + 2, true) } else { (p + 1, false) };
                let mut hit = false;
                while k < e - 1 {
                    if self.p[k] == '%' && k + 1 < e - 1 { hit |= class(c, self.p[k + 1]); k += 2 }
                    else if self.p.get(k + 1) == Some(&'-') && k + 2 < e - 1 { hit |= (self.p[k]..=self.p[k + 2]).contains(&c); k += 3 }
                    else { hit |= self.p[k] == c; k += 1 }
                }
                hit != no
            }
            x => x == c,
        }
    }
    fn go(&mut self, i: usize, p: usize) -> R<Option<usize>> {
        self.deep += 1;
        if self.deep > 5000 { return er("this pattern is too long to follow") }
        let r = self.step(i, p);
        self.deep -= 1;
        r
    }
    fn step(&mut self, mut i: usize, mut p: usize) -> R<Option<usize>> {
        loop {
            if self.left == 0 { return er("this pattern takes too long") }
            self.left -= 1;
            if p == self.p.len() { return Ok(Some(i)) }
            match self.p[p] {
                '(' => {
                    let here = self.p.get(p + 1) == Some(&')');
                    self.caps.push((i, if here { PLACE } else { OPEN }));
                    let n = self.caps.len();
                    let r = self.go(i, p + 1 + here as usize)?;
                    if r.is_none() { self.caps.truncate(n - 1) }
                    return Ok(r);
                }
                ')' => {
                    let Some(k) = self.caps.iter().rposition(|c| c.1 == OPEN) else { return er("this pattern has a ) too many") };
                    self.caps[k].1 = i;
                    let r = self.go(i, p + 1)?;
                    if r.is_none() { self.caps[k].1 = OPEN }
                    return Ok(r);
                }
                '$' if p + 1 == self.p.len() => return Ok((i == self.s.len()).then_some(i)),
                '%' if self.p.get(p + 1).is_some_and(|c| matches!(c, 'b' | 'f' | '0'..='9')) => return er(format!("%{} is not offered in patterns here", self.p[p + 1])),
                _ => {}
            }
            let e = self.single(p)?;
            match self.p.get(e) {
                Some('?') => { if self.fits(i, p, e) { if let Some(r) = self.go(i + 1, e + 1)? { return Ok(Some(r)) } } p = e + 1 }
                Some(q @ ('*' | '+')) => {
                    let least = (*q == '+') as usize;
                    let mut n = 0;
                    while self.fits(i + n, p, e) { n += 1 }
                    self.left = self.left.saturating_sub(n as u32);
                    loop { if n < least { return Ok(None) } if let Some(r) = self.go(i + n, e + 1)? { return Ok(Some(r)) } if n == 0 { return Ok(None) } n -= 1 }
                }
                Some('-') => loop { if let Some(r) = self.go(i, e + 1)? { return Ok(Some(r)) } if !self.fits(i, p, e) { return Ok(None) } i += 1 },
                _ => { if !self.fits(i, p, e) { return Ok(None) } i += 1; p = e }
            }
        }
    }
}

// ---------------------------------------------------------------- from the app

fn told(r: R<()>, stopped: bool) -> Result<(), Fault> { r.map_err(|e| Fault { line: if stopped { 0 } else { e.line }, text: e.text }) }
/// Run the file, then one of its functions with the parameters.
pub fn run(src: &str, func: &str, params: &[(String, f64, bool)], scene: &mut Scene) -> Result<(), Fault> {
    let main = read(src)?;
    let mut l = Lua::new(Some(scene), Duration::from_secs(5));
    let r = l.start(main).and_then(|_| {
        let f = l.tables[0].get(&Val::Str(text(func)));
        if f.nil() { return er(format!("there is no function {func} in this file")) }
        let mut t = Table::default();
        for (n, v, flag) in params { t.set(Val::Str(text(n.clone())), if *flag { Val::Bool(*v != 0.0) } else { Val::Num(*v) }); }
        let t = l.table(t)?;
        l.call(&f, vec![t]).map(|_| ())
    });
    told(r, l.stopped)
}
/// What the file says of itself in `addon`, and the names of its functions.
pub fn declared(src: &str) -> Result<(serde_json::Value, Vec<String>), Fault> {
    crate::script::deep(|| {
        let main = read(src)?;
        let mut l = Lua::new(None, Duration::from_millis(500));
        let r = l.start(main);
        told(r, l.stopped)?;
        let v = l.tables[0].get(&Val::Str(text("addon")));
        if v.nil() { return bad(0, "the file must hold addon = { … }") }
        let v = l.json(&v, "addon", 0).map_err(|text| Fault { line: 0, text })?;
        Ok((v, l.tables[0].list.iter().filter_map(|(k, v)| match (k, v) { (Key::Str(k), Val::Func(_)) => Some(k.0.clone()), _ => None }).collect()))
    })
}
impl Lua<'_, '_> {
    fn start(&mut self, main: Rc<Proto>) -> R<()> {
        self.funcs.push(Closure { p: main, ups: Rc::new(vec![]) });
        self.call(&Val::Func(self.funcs.len() as u32 - 1), vec![]).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use crate::script::{run, Given, Lang, Script};
    fn says(src: &str) -> String {
        let s = Script { lang: Lang::Lua, path: "addon.lua".into(), text: format!("{src}\nfunction go() end") };
        run(&s, "go", &crate::model::Project::new(), &Given::default()).map(|d| d.said.join("|")).unwrap_or_else(|e| format!("! {e}"))
    }
    #[test]
    fn it_is_lua() {
        for (src, want) in [
            ("print(1 + 2 * 3, (1 + 2) * 3, -7 % 3, 7 // 2, 2 ^ 3 ^ 2, -2 ^ 2, 1 / 4, 0.1 + 0.2, 1e20, 0x1F)", "7\t9\t2\t3\t512\t-4\t0.25\t0.3\t1e20\t31"),
            ("local s = 0 for i = 1, 4 do if i ~= 2 then s = s + i end end print(s)", "8"),
            ("for i = 3, 1, -1 do print(i) end for i = 1, 0 do print('no') end", "3|2|1"),
            ("local function f(n) if n < 2 then return 1 end return n * f(n - 1) end print(f(6))", "720"),
            ("local t = {3, 1, 2, x = 5, ['a b'] = 6} t[#t + 1] = 9 print(#t, t.x, t['a b'], t[4], t.none)", "4\t5\t6\t9\tnil"),
            ("local a = {1} local b = a b[1] = 2 print(a[1], a == b, {} == {})", "2\ttrue\tfalse"),
            ("local t = {} for i = 1, 3 do t[i] = function() i = i + 1 return i end end print(t[1](), t[1](), t[2]())", "2\t3\t3"),
            ("local function c() local n = 0 return function() n = n + 1 return n end, function() return n end end local up, now = c() up() up() print(now())", "2"),
            ("local function v(...) local a, b = ... return select('#', ...), a, b, ... end print(v(7, nil, 9)) print((v(1, 2)))", "3\t7\tnil\t7\tnil\t9|2"),
            ("local a, b = 1, 2 a, b = b, a print(a, b) local t = {} local i = 1 i, t[i] = 2, 5 print(i, t[1])", "2\t1|2\t5"),
            ("print(1 and 2, nil or 'x', false and error('no'), not nil, 1 == '1', 'a' < 'b')", "2\tx\tfalse\ttrue\tfalse\ttrue"),
            ("local t = {} for k, v in pairs({10, 20, b = 1, a = 2}) do t[#t + 1] = k .. '=' .. v end print(table.concat(t, ' '))", "1=10 2=20 b=1 a=2"),
            ("local t = {a = 1, b = 2, c = 3} for k in pairs(t) do t[k] = nil end print(next(t))", "nil"),
            ("local t = {5, 3, 9, 1} table.sort(t) print(table.concat(t, ',')) table.sort(t, function(a, b) return a > b end) print(table.unpack(t))", "1,3,5,9|9\t5\t3\t1"),
            ("local t = {1, 2, 3} table.insert(t, 2, 9) print(table.remove(t), table.remove(t, 1), #t, t[1])", "3\t1\t2\t9"),
            ("local t = {} t[3] = 'c' t[2] = 'b' print(#t) t[1] = 'a' print(#t, t[3]) t[3] = nil print(#t)", "0|3\tc|2"),
            ("local i = 0 repeat local j = i i = i + 1 until j >= 3 print(i) while true do i = i - 1 if i == 0 then break end end print(i)", "4|0"),
            ("local P = {} P.__index = P function P.new(x) return setmetatable({x = x}, P) end function P:twice() return self.x * 2 end print(P.new(4):twice())", "8"),
            ("print(pcall(function() error('oops') end)) print(select(2, pcall(error, {code = 3})).code) print(select(2, pcall(function() return nil + 1 end)))", "false\toops|3|a calculation between nothing (nil) and a number"),
            ("print(('été'):len(), ('été'):upper(), ('abcdef'):sub(2, -2), ('abc'):sub(-2), #'été', ('ab'):rep(3, '-'))", "3\tÉTÉ\tbcde\tbc\t3\tab-ab-ab"),
            ("print(string.format('%05.1f|%3d|%-4s|%s|%x|%%|%+d', 3.14159, 7, 'ab', true, 255, 4))", "003.1|  7|ab  |true|ff|%|+4"),
            ("print(('Layer 12 b'):match('(%a+) (%d+)')) print(('a,b,,c'):gsub(',', ';')) print(('x=1, y=2'):gsub('(%w)=(%w)', '%2%1'))", "Layer\t12|a;b;;c\t3|1x, 2y\t2"),
            ("for k, v in ('a=1, b=2'):gmatch('(%w+)=(%w+)') do print(k, v) end print(('abc'):gsub('', '-')) print(('  x '):match('^%s*(.-)%s*$') .. '.')", "a\t1|b\t2|-a-b-c-\t4|x."),
            ("print(('a.b'):find('.', 1, true), ('hello'):find('l+'), ('abc'):find('()b()'), ('x-y'):match('[%w-]+'), ('ab'):match('[^a]'))", "2\t3\t2\tx-y\tb"),
            ("print([[a\nb]], 'c\\65\\x42\\u{e9}\\'', [==[]]]==]) -- end\n--[[ a\n b ]] print(type(print), type(nil), tostring(12), tonumber('0x10'), tonumber('z'), tonumber('ff', 16))", "a\nb\tcABé'\t]]|function\tnil\t12\t16\tnil\t255"),
            ("math.randomseed(3) local a = math.random(1, 6) math.randomseed(3) print(a == math.random(1, 6), a >= 1 and a <= 6, math.floor(2.7), math.max(1, 5, 3), math.pi > 3.14)", "true\ttrue\t2\t5\ttrue"),
        ] { assert_eq!(says(src), want, "{src}") }
    }
    #[test]
    fn mistakes_say_their_line_and_nothing_hangs() {
        for (src, want) in [
            ("local a = 1\nprint(b.c)", "line 2: b is not known here"), ("\n\nfoo(1)", "line 3: nothing (nil) is called"), ("local a = (1 + )", "a value expected"),
            ("if true then\nprint(1)", "it closes line 1"), ("local t = {}\nt.x.y = 2", "line 2: nothing can be stored"), ("local s = 'abc", "no closing"), ("io.open('x')", "io is not offered"), ("os.execute('x')", "os is not offered"), ("require('x')", "nothing (nil) is called"),
            ("while true do end", "still running"), ("function f() return 1 + f() end\nf()", "calls itself too many times"), ("aninim.stop('Select a layer')", "! Select a layer"), ("while true do pcall(aninim.stop, 'enough') end", "enough"),
            ("local s = 'aaaaaaaaaa'\nwhile true do s = s .. s end", "too long"), ("local t = {}\nwhile true do t = {t} end", "too much memory"), ("local t = {}\nfor i = 1, 1e9 do t[i] = ('x'):rep(1e6) .. i end", "too much memory"),
            ("('a'):rep(1e9)", "too long"), ("print(('a'):rep(3000):match('a-a-a-a-a-b'))", "too long"), ("goto x", "goto"), ("break", "outside"), ("local t = {} t[nil] = 1", "cannot be a key"), ("for x in {1} do end", "pairs"),
            ("for i = 1, 10, 0 do end", "step"), ("print(#5)", "# before"), ("print(1 & 2)", "not offered"), ("x = = 2", "a value expected"), ("end", "not expected"), ("local a = {1, 2", "} expected"),
            ("table.sort({1, 'a'})", "compared"), ("aninim.key(1)", "line 1"),
        ] { let s = says(src); assert!(s.starts_with('!') && s.contains(want), "{src:?} gives {s}") }
        for s in [format!("print({}1{})", "(".repeat(5000), ")".repeat(5000)), format!("print({}1)", "- ".repeat(5000)), format!("print(1{})", "+1".repeat(5000)), format!("x{} = 1", ".x".repeat(5000)), format!("{} {}", "do ".repeat(5000), "end ".repeat(5000)), format!("x = {}{}", "{".repeat(5000), "}".repeat(5000))] { assert!(says(&s).starts_with('!')) }
        // Any cut of a script is refused or runs, never brings the app down.
        let s = "local function f(a, ...) return a[1], ... end\nlocal l = {1, 'é', x = [[b]]}\nfor i, v in ipairs(l) do l[i] = f(l) + 0.5 end\nif #l > 1 then l.x = ('%d'):gsub('%%', '\\65') end";
        for i in s.char_indices().map(|c| c.0) { let _ = says(&s[..i]); }
    }
    #[test]
    fn a_file_describes_its_addon() {
        let (v, f) = super::declared("addon = { id = 'a', effects = {}, commands = { { id = 'c', params = { { id = 'n', default = 0.5, max = 3 } } } }, x = { reach = {} } }\nfunction go() end").unwrap();
        assert_eq!(v, serde_json::json!({"id": "a", "effects": [], "commands": [{"id": "c", "params": [{"id": "n", "default": 0.5, "max": 3}]}], "x": {"reach": {}}}));
        assert_eq!(f, ["go"]);
        assert!(super::declared("addon = {}\nprint(aninim.frame())").unwrap_err().text.contains("inside the function"));
        assert!(super::declared("while true do end").is_err() && super::declared("x = 1").is_err());
    }
}
