//! A trace of what the effects viewer does, written to `fx-trace.log` beside the preferences,
//! to see why frames come late or playback waits. Repeated lines are counted, not written again.
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

struct Log { file: Option<std::fs::File>, start: Instant, last: String, repeats: u32 }
fn log() -> &'static Mutex<Log> {
    static L: OnceLock<Mutex<Log>> = OnceLock::new();
    L.get_or_init(|| {
        let file = if cfg!(test) { None } else {
            crate::prefs::data_dir().and_then(|d| { let _ = std::fs::create_dir_all(&d); std::fs::File::create(d.join("fx-trace.log")).ok() })
        };
        Mutex::new(Log { file, start: Instant::now(), last: String::new(), repeats: 0 })
    })
}
pub fn on() -> bool { !cfg!(test) }
pub fn line(s: String) {
    if !on() { return }
    let mut l = log().lock().unwrap_or_else(|e| e.into_inner());
    if s == l.last { l.repeats += 1; return }
    let t = l.start.elapsed().as_secs_f64() * 1000.0;
    let r = std::mem::take(&mut l.repeats);
    let thread = std::thread::current().name().unwrap_or("worker").to_string();
    if let Some(f) = &mut l.file {
        if r > 0 { let _ = writeln!(f, "           (x{r} more)"); }
        let _ = writeln!(f, "{t:10.1} [{thread}] {s}");
        let _ = f.flush();
    }
    l.last = s;
}
#[macro_export]
macro_rules! fxlog { ($($a:tt)*) => { if $crate::fxlog::on() { $crate::fxlog::line(format!($($a)*)) } } }
