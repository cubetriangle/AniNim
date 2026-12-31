//! Python for addons: the commands run in the Python installed on the computer, a program of its
//! own that asks the app for each thing it reads or changes in the scene. That Python can do all
//! that Python can (files, network): the app asks before the first command of an addon. What an
//! addon says of itself, `addon = {…}`, is read here without running anything.
use crate::script::{Fault, Given, Scene, Script, BUILT, V};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use web_time::Instant;

/// Python takes a moment to start, and may load big libraries.
const MAX_TIME: Duration = Duration::from_secs(10);
/// Longest line of the exchange.
const MAX_LINE: u64 = 32 << 20;
const EXE: &str = if cfg!(windows) { "python.exe" } else { "python3" };

// ---------------------------------------------------------------- which Python

/// The Python to use: the one chosen in the preferences, one in a `python` folder beside the app,
/// the newest installed, or the first on the PATH.
pub fn find(chosen: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = chosen.filter(|p| p.is_file()) { return Some(p.to_path_buf()) }
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("python").join(EXE)));
    let mut all = installed();
    all.sort_by_key(|x| std::cmp::Reverse(x.0));
    beside.into_iter().chain(all.into_iter().filter(|x| x.0 >= (3, 8)).map(|x| x.1))
        // The one of WindowsApps may be a door to the Store rather than Python.
        .chain(std::env::var_os("PATH").iter().flat_map(|v| std::env::split_paths(v).collect::<Vec<_>>()).filter(|d| d.is_absolute() && !d.to_string_lossy().contains("WindowsApps")).map(|d| d.join(EXE)))
        .find(|p| p.is_file())
}
#[cfg(any(windows, test))]
fn version(tag: &str) -> (u32, u32) {
    let mut n = tag.split(|c: char| !c.is_ascii_digit()).map(|x| x.parse().unwrap_or(0));
    (n.next().unwrap_or(0), n.next().unwrap_or(0))
}
/// What the installers of Python write in the registry.
#[cfg(windows)]
fn installed() -> Vec<((u32, u32), PathBuf)> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::*;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let open = |root: HKEY, path: &str| { let mut h: HKEY = std::ptr::null_mut(); (unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut h) } == ERROR_SUCCESS).then_some(h) };
    let value = |h: HKEY, name: &str| {
        let mut buf = vec![0u16; 1024];
        let (mut kind, mut len) = (0u32, (buf.len() * 2) as u32);
        let r = unsafe { RegQueryValueExW(h, wide(name).as_ptr(), std::ptr::null(), &mut kind, buf.as_mut_ptr().cast(), &mut len) };
        (r == ERROR_SUCCESS && kind == REG_SZ).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).min(buf.len())]).trim_end_matches('\0').to_string())
    };
    let mut v = vec![];
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        const CORE: &str = "Software\\Python\\PythonCore";
        let Some(h) = open(root, CORE) else { continue };
        for i in 0..64 {
            let mut name = [0u16; 256];
            let mut len = 256;
            if unsafe { RegEnumKeyExW(h, i, name.as_mut_ptr(), &mut len, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) } != ERROR_SUCCESS { break }
            let tag = String::from_utf16_lossy(&name[..len as usize]);
            let Some(k) = open(root, &format!("{CORE}\\{tag}\\InstallPath")) else { continue };
            if let Some(p) = value(k, "ExecutablePath").map(PathBuf::from).or_else(|| value(k, "").map(|d| Path::new(&d).join(EXE))) { if p.is_file() { v.push((version(&tag), p)) } }
            unsafe { RegCloseKey(k) };
        }
        unsafe { RegCloseKey(h) };
    }
    v
}
/// An app started from the Finder has a short PATH: the usual places of Homebrew and python.org.
#[cfg(not(windows))]
fn installed() -> Vec<((u32, u32), PathBuf)> {
    if !cfg!(target_os = "macos") { return vec![] }
    ["/opt/homebrew/bin", "/usr/local/bin", "/Library/Frameworks/Python.framework/Versions/Current/bin"].iter().map(|d| ((3, 8), Path::new(d).join(EXE))).collect()
}

// ---------------------------------------------------------------- running a command

fn give(v: V) -> Value {
    match v {
        V::Null => Value::Null, V::Bool(b) => json!(b), V::Str(s) => json!(&*s), V::Layer(i) => json!({ "layer": i }), V::Effect(i) => json!({ "effect": i }),
        V::Num(n) => if n == n.trunc() && n.abs() < 1e15 { json!(n as i64) } else { json!(n) },
        V::List(l) => l.into_iter().map(give).collect(),
    }
}
fn take(v: &Value) -> V {
    match v {
        Value::Null => V::Null, Value::Bool(b) => V::Bool(*b), Value::String(s) => V::Str(s.as_str().into()), Value::Number(n) => V::Num(n.as_f64().unwrap_or(0.0)),
        Value::Array(a) => V::List(a.iter().map(take).collect()),
        Value::Object(o) => { let id = |k: &str| o.get(k).and_then(Value::as_u64).map(|i| i as u32); id("layer").map(V::Layer).or(id("effect").map(V::Effect)).unwrap_or(V::Null) }
    }
}
pub fn run(s: &Script, func: &str, given: &Given, scene: &mut Scene) -> Result<(), Fault> {
    let fail = |text: String| Err(Fault { line: 0, text });
    let Some(exe) = &given.python else { return fail("This command is written in Python, and no Python was found. Install it from python.org, or choose it in the preferences, page Addons.".into()) };
    let path = std::path::absolute(&s.path).unwrap_or(s.path.clone());
    let params: serde_json::Map<String, Value> = given.params.iter().map(|(n, v, flag)| (n.clone(), if *flag { json!(*v != 0.0) } else { give(V::Num(*v)) })).collect();
    let first = json!({ "path": path.to_string_lossy(), "text": s.text, "run": func, "params": params, "functions": BUILT.as_slice() }).to_string();
    let mut c = Command::new(exe);
    // -I: neither the current folder nor the user's variables change what is loaded.
    c.args(["-I", "-B", "-X", "utf8", "-c", include_str!("../assets/addon/bridge.py")]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); } // no console window
    let mut child = match c.spawn() { Ok(c) => c, Err(e) => return fail(format!("Python did not start ({}): {e}", exe.display())) };
    let (Some(mut inp), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return fail("Python did not start".into()) };
    // Each way has its thread: a Python that no longer reads or writes cannot hold the app.
    let (say, lines) = mpsc::channel::<String>();
    std::thread::spawn(move || for l in lines { if inp.write_all(l.as_bytes()).and_then(|_| inp.write_all(b"\n")).and_then(|_| inp.flush()).is_err() { break } });
    let (tell, heard) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut r = BufReader::new(out);
        loop {
            let mut l = vec![];
            match r.by_ref().take(MAX_LINE).read_until(b'\n', &mut l) { Ok(n) if n > 0 && l.ends_with(b"\n") => if tell.send(l).is_err() { break }, _ => break }
        }
    });
    let _ = say.send(first);
    let end = Instant::now() + MAX_TIME;
    let r = loop {
        let l = match heard.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(l) => l,
            Err(mpsc::RecvTimeoutError::Timeout) => break fail(format!("still running after {} seconds: stopped", MAX_TIME.as_secs())),
            Err(_) => break fail("Python stopped before the end of the command".into()),
        };
        // Python always has something to say in time, but not for ever.
        if Instant::now() > end { break fail(format!("still running after {} seconds: stopped", MAX_TIME.as_secs())) }
        let Ok(m) = serde_json::from_slice::<Value>(&l) else { break fail("Python answered something that cannot be read".into()) };
        if let Some(t) = m["print"].as_str() { scene.say(t) }
        else if let Some(n) = m["call"].as_str() {
            let V::List(a) = take(&m["args"]) else { break fail("Python answered something that cannot be read".into()) };
            let r = match scene.call(n, a) { Ok(v) => json!({ "ok": give(v) }), Err(e) => json!({ "error": e }) };
            let _ = say.send(r.to_string());
        }
        else if let Some(t) = m["fail"].as_str() { break Err(Fault { line: m["line"].as_u64().unwrap_or(0) as usize, text: t.into() }) }
        else { break Ok(()) }
    };
    // It is over, whatever the addon left running in it.
    let _ = child.kill();
    let _ = child.wait();
    r
}

// ---------------------------------------------------------------- addon = {…}

struct Literal { c: Vec<char>, i: usize, line: usize }
type Lit<T> = Result<T, Fault>;
/// The value given to `addon` at the start of a line of the file, read without running it: text,
/// numbers, True, False, None, lists and dictionaries of them.
pub fn declared(src: &str) -> Lit<Value> {
    let mut l = Literal { c: src.replace("\r\n", "\n").chars().collect(), i: 0, line: 1 };
    let mut fresh = true;
    while l.i < l.c.len() {
        let c = l.c[l.i];
        if c == '#' { while l.i < l.c.len() && l.c[l.i] != '\n' { l.i += 1 } continue }
        if c == '"' || c == '\'' { l.quoted(false)?; fresh = false; continue }
        if fresh && l.word() == "addon" {
            let (i, line) = (l.i, l.line);
            l.i += 5;
            l.blank(false);
            if l.c.get(l.i) == Some(&'=') && l.c.get(l.i + 1) != Some(&'=') {
                l.i += 1;
                l.blank(false);
                let v = l.value(0)?;
                l.blank(false);
                return if matches!(l.c.get(l.i), None | Some('\n' | '#' | ';')) { Ok(v) } else { l.bad("addon = {…} holds plain values only: no calculation or function") };
            }
            (l.i, l.line) = (i, line);
        }
        fresh = c == '\n';
        if fresh { l.line += 1 }
        l.i += 1;
    }
    Err(Fault { line: 0, text: "the file must hold addon = {…}, at the start of a line".into() })
}
impl Literal {
    fn bad<T>(&self, t: &str) -> Lit<T> { Err(Fault { line: self.line, text: t.into() }) }
    fn word(&self) -> String { self.c[self.i..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').collect() }
    /// Skip spaces and comments, and line ends inside brackets.
    fn blank(&mut self, lines: bool) {
        while let Some(c) = self.c.get(self.i) {
            match c {
                '\n' if lines => self.line += 1,
                '\\' if self.c.get(self.i + 1) == Some(&'\n') => { self.i += 1; self.line += 1 }
                '#' if lines => { while self.c.get(self.i).is_some_and(|c| *c != '\n') { self.i += 1 } continue }
                '\n' => return,
                c if c.is_whitespace() => {}
                _ => return,
            }
            self.i += 1;
        }
    }
    fn quoted(&mut self, raw: bool) -> Lit<String> {
        let q = self.c[self.i];
        let three = self.c.get(self.i + 1) == Some(&q) && self.c.get(self.i + 2) == Some(&q);
        self.i += if three { 3 } else { 1 };
        let from = self.line;
        let mut s = String::new();
        loop {
            let Some(&c) = self.c.get(self.i) else { return Err(Fault { line: from, text: "this text is never closed".into() }) };
            if c == q && (!three || self.c.get(self.i + 1) == Some(&q) && self.c.get(self.i + 2) == Some(&q)) { self.i += if three { 3 } else { 1 }; return Ok(s) }
            if c == '\n' { if !three { return self.bad("this text is never closed") } self.line += 1 }
            self.i += 1;
            if c != '\\' { s.push(c); continue }
            let Some(&e) = self.c.get(self.i) else { continue };
            self.i += 1;
            if e == '\n' { self.line += 1 }
            if raw { s.push('\\'); s.push(e); continue }
            match e {
                'n' => s.push('\n'), 't' => s.push('\t'), 'r' => s.push('\r'), '\\' | '\'' | '"' => s.push(e), '\n' => {}
                'x' | 'u' | 'U' => {
                    let n = match e { 'x' => 2, 'u' => 4, _ => 8 };
                    let h = self.c.get(self.i..self.i + n).and_then(|h| u32::from_str_radix(&h.iter().collect::<String>(), 16).ok()).and_then(char::from_u32);
                    let Some(h) = h else { return self.bad(&format!("\\{e} takes {n} hexadecimal digits")) };
                    s.push(h);
                    self.i += n;
                }
                _ => { s.push('\\'); s.push(e) }
            }
        }
    }
    fn value(&mut self, deep: u32) -> Lit<Value> {
        if deep > 16 { return self.bad("this is nested too deep") }
        const PLAIN: &str = "addon = {…} holds plain values only: text, numbers, True, False, None, lists and dictionaries";
        let Some(&c) = self.c.get(self.i) else { return self.bad("a value expected") };
        match c {
            '{' => {
                let from = self.line;
                self.i += 1;
                let mut m = serde_json::Map::new();
                loop {
                    self.blank(true);
                    match self.c.get(self.i) { Some('}') => { self.i += 1; return Ok(Value::Object(m)) } None => return Err(Fault { line: from, text: "this { is never closed".into() }), _ => {} }
                    let at = self.line;
                    let Value::String(k) = self.value(deep + 1)? else { return Err(Fault { line: at, text: "a name in quotes expected here".into() }) };
                    self.blank(true);
                    if self.c.get(self.i) != Some(&':') { return self.bad(&format!(": expected after \"{k}\"")) }
                    self.i += 1;
                    self.blank(true);
                    let v = self.value(deep + 1)?;
                    if m.insert(k.clone(), v).is_some() { return Err(Fault { line: at, text: format!("\"{k}\" is there twice") }) }
                    self.comma('}')?;
                }
            }
            '[' | '(' => {
                let (from, close) = (self.line, if c == '[' { ']' } else { ')' });
                self.i += 1;
                let mut v = vec![];
                loop {
                    self.blank(true);
                    match self.c.get(self.i) { Some(x) if *x == close => { self.i += 1; return Ok(Value::Array(v)) } None => return Err(Fault { line: from, text: format!("this {c} is never closed") }), _ => {} }
                    v.push(self.value(deep + 1)?);
                    self.comma(close)?;
                    // ("a text" in brackets) is that text, not a list.
                    if c == '(' && v.len() == 1 && self.c.get(self.i) == Some(&')') && self.c[..self.i].iter().rev().find(|x| !x.is_whitespace()) != Some(&',') { self.i += 1; return Ok(v.remove(0)) }
                }
            }
            '"' | '\'' => self.texts(deep),
            '-' | '+' | '.' | '0'..='9' => {
                let s = self.i;
                self.i += 1;
                while self.c.get(self.i).is_some_and(|x| x.is_ascii_alphanumeric() || matches!(x, '.' | '_') || (matches!(x, '+' | '-') && matches!(self.c[self.i - 1], 'e' | 'E'))) { self.i += 1 }
                let t: String = self.c[s..self.i].iter().filter(|c| **c != '_').collect();
                if let Ok(n) = t.trim_start_matches('+').parse::<i64>() { return Ok(json!(n)) }
                match t.parse::<f64>() { Ok(n) if n.is_finite() => Ok(if n == n.trunc() && n.abs() < 1e15 { json!(n as i64) } else { json!(n) }), _ => self.bad(&format!("{t} is not a number")) }
            }
            _ => {
                let w = self.word();
                if matches!(&*w.to_lowercase(), "r" | "u") && matches!(self.c.get(self.i + 1), Some('"' | '\'')) { return self.texts(deep) }
                let v = match &*w { "True" => json!(true), "False" => json!(false), "None" => Value::Null, _ => return self.bad(PLAIN) };
                self.i += w.len();
                Ok(v)
            }
        }
    }
    /// A text, and those that follow it: "a" "b" is "ab".
    fn texts(&mut self, deep: u32) -> Lit<Value> {
        let mut s = String::new();
        loop {
            let raw = match self.c.get(self.i) { Some('r' | 'R') => { self.i += 1; true } Some('u' | 'U') => { self.i += 1; false } _ => false };
            s += &self.quoted(raw)?;
            self.blank(deep > 0);
            let next = |i: usize| matches!(self.c.get(i), Some('"' | '\''));
            if !(next(self.i) || matches!(self.c.get(self.i), Some('r' | 'R' | 'u' | 'U')) && next(self.i + 1)) { return Ok(json!(s)) }
        }
    }
    fn comma(&mut self, close: char) -> Lit<()> {
        self.blank(true);
        match self.c.get(self.i) { Some(',') => { self.i += 1; self.blank(true); Ok(()) } Some(x) if *x == close => Ok(()), None => Ok(()), _ => self.bad(&format!(", or {close} expected")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::Lang;
    #[test]
    fn a_file_describes_its_addon_without_being_run() {
        let v = declared("\"\"\"Notes\naddon = {'no': 1}\n\"\"\"\nimport os  # addon = 3\nif addon == 2: pass\naddon = {\n  'id': \"a\", # why\n  \"t\": 'l\\'é\\n' \"b\" r'\\d',\n  \"n\": [1, -2.5, 1_000, 1e3, .5,], \"b\": (True, None), 'one': ('x'), 'two': ('x',),\n  \"d\": {}\n}  # end\nos.remove('x')").unwrap();
        assert_eq!(v, json!({"id": "a", "t": "l'é\nb\\d", "n": [1, -2.5, 1000, 1000, 0.5], "b": [true, null], "one": "x", "two": ["x"], "d": {}}));
        for (src, line, want) in [
            ("x = 1", 0, "must hold"), ("addon = {\n 'id': name }", 2, "plain values"), ("addon = {\n 'a' 1}", 2, ": expected"), ("addon = {'a': 1\n 'b': 2}", 2, ", or }"), ("addon = {'a': [1", 1, "never closed"),
            ("\naddon = {'a': 'b\n'}", 2, "never closed"), ("addon = {'a': 1, 'a': 2}", 1, "twice"), ("addon = {'a': 1 + 2}", 1, ", or }"), ("addon = {} + x", 1, "plain values"), ("addon = {1: 2}", 1, "in quotes"),
        ] { let e = declared(src).unwrap_err(); assert!(e.line == line && e.text.contains(want), "{src:?}: {e}") }
        assert!(declared(&format!("addon = {}", "[".repeat(9999))).is_err());
        let s = "addon = {'a': \"é\\u00e9\", 'b': [(1, 2.5), r'x', None]}";
        for i in s.char_indices().map(|c| c.0) { let _ = declared(&s[..i]); }
    }
    #[test]
    fn a_command_runs_in_python_and_cannot_hang_the_app() {
        let Some(python) = find(None) else { eprintln!("no Python here: not tested"); return };
        assert!(find(Some(&python)) == Some(python.clone()) && version("3.13-32") == (3, 13));
        let d = crate::prefs::data_dir().unwrap().join("addon-tests").join("python é");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("beside_me.py"), "def twice(x):\n    return x * 2\ndef fail():\n    return 1 / 0\n").unwrap();
        let p = crate::model::Project::new();
        let g = Given { layers: vec![p.columns[0].obj], frame: 0, params: vec![("n".into(), 3.0, false), ("on".into(), 0.0, true)], python: Some(python) };
        let says = |src: &str, g: &Given| crate::script::run(&Script { lang: Lang::Python, path: d.join("addon.py"), text: src.into() }, "go", &p, g).map(|d| d.said.join("|")).unwrap_or_else(|e| format!("! {e}"));
        let ok = "import aninim, sys, os\nfrom beside_me import twice\ndef go(param):\n    print(twice(param.n), param.on, 'é✓')\n    print('a', end=''); print('b\\nc'); os.write(1, b'lost'); sys.stdout.write('end')\n    l = aninim.selected()[0]\n    assert l in {l} and l == aninim.layers()[0]\n    for i in range(300): aninim.key(l, 'X', i + 1, i)\n    print(len(aninim.keys(l, 'X')), input is not None)";
        assert_eq!(says(ok, &g), "6 False é✓|ab|c|end300 True");
        for (src, want) in [
            ("def go(p):\n    x = 1\n    y = x + 'a'", "! line 3: TypeError"), ("def go(p):\n  return (", "! line 2: "), ("import aninim\ndef go(p):\n    aninim.stop('Select a layer')", "! Select a layer"),
            ("import aninim\ndef go(p):\n    aninim.key(aninim.selected()[0], 'X', 1, float('nan'))", "! line 3: a number here has no value"), ("x = 1", "! there is no function go"), ("import beside_me\ndef go(p):\n    beside_me.fail()", "! line 3: ZeroDivisionError"),
            ("import os\ndef go(p): os._exit(3)", "! Python stopped"), ("def go(p): input()", "! line 1: EOFError"), ("def go(p): raise SystemExit", ""), ("import nothing_like_this", "! line 1: ModuleNotFoundError"),
            ("def go(p):\n while True: pass", "! still running"),
        ] { let s = says(src, &g); assert!(s.starts_with(want) && (!want.is_empty() || s.is_empty()), "{src:?} gives {s}") }
        assert!(says(ok, &Given { python: None, ..g.clone() }).contains("no Python was found"));
        assert!(says(ok, &Given { python: Some(d.join("no.exe")), ..g }).contains("did not start"));
    }
}
