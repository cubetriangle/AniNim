//! Autosave: a copy of the scene kept aside while it has unsaved changes, offered at the next
//! launch when the app did not close properly. The scene's own file is never written.
//!
//! Each running AniNim has a folder in `%APPDATA%/AniNim/autosave`, with a file it keeps locked:
//! a folder nobody holds was left by a crash. Saving, closing or replacing the scene deletes it.
use crate::io;
use crate::model::Project;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

/// Minutes offered in the preferences.
pub const MINUTES: [u32; 6] = [1, 2, 5, 10, 15, 30];
const COPY: &str = "scene.anm";
const ABOUT: &str = "about.json";
const LOCK: &str = "lock";

/// Written beside the copy: the scene's name, and its file when it has one.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
struct About { name: String, path: Option<PathBuf> }

/// A copy left by an AniNim that did not close properly.
#[derive(Clone, PartialEq, Debug)]
pub struct Found { pub dir: PathBuf, pub name: String, pub path: Option<PathBuf>, pub when: SystemTime }
impl Found {
    pub fn file(&self) -> PathBuf { self.dir.join(COPY) }
    /// The scene's own file, unless it is gone or was saved again after this copy.
    pub fn target(&self) -> Option<PathBuf> {
        let p = self.path.as_ref()?;
        let saved = std::fs::metadata(p).and_then(|m| m.modified()).ok()?;
        (saved <= self.when).then(|| p.clone())
    }
}

#[derive(Default)]
pub struct Autosave {
    /// Where every folder is; nothing is ever written without it (tests).
    home: Option<PathBuf>,
    /// This app's folder and its lock, made with the first copy.
    own: Option<(PathBuf, File)>,
    /// Raised when the copy is no longer wanted: a write still running then drops its result.
    turn: Arc<Mutex<u64>>,
    job: Option<(JoinHandle<Result<(), String>>, Project)>,
    /// The scene as last copied.
    kept: Option<Project>,
    /// Since when there are changes no copy has.
    since: Option<f64>,
    looked: Option<f64>,
    /// When the copy on disk was made.
    pub last: Option<SystemTime>,
    pub found: Vec<Found>,
}

/// What `Autosave::look` asks for.
#[derive(PartialEq, Debug)]
pub enum Next { Nothing, Wait(f64), Copy }

impl Autosave {
    /// Keep copies under `home`, and look for those left there.
    pub fn start(&mut self, home: PathBuf) {
        self.found = scan(&home);
        self.home = Some(home);
    }
    /// The write that ended since the last call, if any.
    pub fn ended(&mut self, now: f64) -> Option<Result<(), String>> {
        if !self.job.as_ref()?.0.is_finished() { return None }
        let (h, p) = self.job.take()?;
        let r = h.join().unwrap_or_else(|_| Err("the copy could not be written".into()));
        match r {
            Ok(()) => (self.kept, self.since, self.last) = (Some(p), None, Some(SystemTime::now())),
            // Tried again after the usual delay.
            Err(_) => self.since = Some(now),
        }
        Some(r)
    }
    /// Whether it is time for a copy, every `every` seconds of unsaved changes. The scene is
    /// compared once a second at most.
    pub fn look(&mut self, p: &Project, saved: &Project, now: f64, every: f64) -> Next {
        if self.home.is_none() { return Next::Nothing }
        if self.job.is_some() { return Next::Wait(0.5) }
        if let Some(t) = self.looked { if now - t < 1.0 { return Next::Wait(1.0 - (now - t)) } }
        self.looked = Some(now);
        if p == saved {
            if self.kept.is_some() { self.clear() }
            self.since = None;
            return Next::Nothing;
        }
        if self.kept.as_ref() == Some(p) { self.since = None; return Next::Nothing }
        let left = every - (now - *self.since.get_or_insert(now));
        if left > 0.0 { Next::Wait(left) } else { Next::Copy }
    }
    /// Write `copy`, which is `p` ready for its file, on a thread of its own.
    pub fn write(&mut self, copy: Project, p: Project, path: Option<PathBuf>, now: f64) -> Result<(), String> {
        // Whatever goes wrong here is tried again later, not at every picture.
        self.since = Some(now);
        let dir = self.folder()?;
        let turn = self.turn.clone();
        let mine = turn.lock().map(|t| *t).unwrap_or(0);
        let h = std::thread::spawn(move || {
            let next = dir.join(format!("next-{mine}.anm"));
            io::save(&copy, &next)?;
            // On the disk itself before it replaces the copy before it: a power cut leaves one of them.
            let e = |e: std::io::Error| e.to_string();
            File::options().write(true).open(&next).and_then(|f| f.sync_all()).map_err(e)?;
            let t = turn.lock().map_err(|e| e.to_string())?;
            if *t != mine { return std::fs::remove_file(&next).map_err(e) }
            about(&dir, &About { name: copy.name.clone(), path })?;
            std::fs::rename(&next, dir.join(COPY)).map_err(e)
        });
        self.job = Some((h, p));
        Ok(())
    }
    fn folder(&mut self) -> Result<PathBuf, String> {
        if let Some((d, _)) = &self.own { return Ok(d.clone()) }
        let home = self.home.as_ref().ok_or("no folder for the copies")?;
        let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
        let dir = home.join(format!("{t}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let f = File::create(dir.join(LOCK)).map_err(|e| e.to_string())?;
        f.try_lock().map_err(|e| e.to_string())?;
        self.own = Some((dir.clone(), f));
        Ok(dir)
    }
    /// The scene is saved, or let go: its copy is deleted.
    pub fn clear(&mut self) {
        // Held while deleting, so that a write ending now cannot put the copy back.
        let turn = self.turn.clone();
        let mut t = turn.lock().unwrap_or_else(|e| e.into_inner());
        *t += 1;
        if let Some((d, _)) = &self.own { for f in [COPY, ABOUT] { let _ = std::fs::remove_file(d.join(f)); } }
        (self.job, self.kept, self.since, self.last) = (None, None, None, None);
    }
    /// The app closes properly.
    pub fn close(&mut self) {
        self.clear();
        // The lock goes first: Windows keeps a folder with an open file in it.
        if let Some((d, f)) = self.own.take() { drop(f); let _ = std::fs::remove_dir_all(d); }
    }
    /// The scene `p` was opened from `f`: that copy becomes this app's own, so that it stays on
    /// the disk until the scene is saved.
    pub fn adopt(&mut self, f: &Found, p: Project) -> Result<(), String> {
        let dir = self.folder()?;
        about(&dir, &About { name: p.name.clone(), path: f.target() })?;
        std::fs::rename(f.file(), dir.join(COPY)).map_err(|e| e.to_string())?;
        (self.kept, self.last) = (Some(p), Some(f.when));
        self.forget(f);
        Ok(())
    }
    /// Delete a copy that was left.
    pub fn forget(&mut self, f: &Found) {
        let _ = std::fs::remove_dir_all(&f.dir);
        self.found.retain(|x| x.dir != f.dir);
    }
}

fn about(dir: &Path, a: &About) -> Result<(), String> {
    std::fs::write(dir.join(ABOUT), serde_json::to_vec(a).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
/// No running app holds this folder.
fn free(dir: &Path) -> bool {
    match File::options().write(true).open(dir.join(LOCK)) {
        Ok(f) => f.try_lock().is_ok(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}
/// Copies left under `home`, the latest first. Folders without any are swept once a day old: a
/// younger one may belong to an app that is only starting.
fn scan(home: &Path) -> Vec<Found> {
    let mut l = vec![];
    for d in std::fs::read_dir(home).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.is_dir() && free(d)) {
        let Ok(when) = std::fs::metadata(d.join(COPY)).and_then(|m| m.modified()) else {
            let old = std::fs::metadata(&d).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > Duration::from_secs(86400));
            if old { let _ = std::fs::remove_dir_all(&d); }
            continue;
        };
        let a = std::fs::read(d.join(ABOUT)).ok().and_then(|b| serde_json::from_slice::<About>(&b).ok()).unwrap_or(About { name: "Untitled".into(), path: None });
        // A scene goes by the name of its file, as in the recent ones.
        let name = a.path.as_ref().and_then(|p| p.file_stem()).map_or(a.name, |n| n.to_string_lossy().into());
        l.push(Found { dir: d, name, path: a.path, when });
    }
    l.sort_by(|a, b| b.when.cmp(&a.when));
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    fn home(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aninim-autosave-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    fn changed() -> Project { let mut p = Project::new(); p.name = "Walk".into(); p.new_drawing(0, 3); p }
    fn wait(a: &mut Autosave) -> Result<(), String> {
        loop { if let Some(r) = a.ended(0.0) { return r } std::thread::sleep(Duration::from_millis(5)) }
    }
    #[test]
    fn copies_are_due_only_with_new_changes() {
        let h = home("due");
        let (mut a, saved, p) = (Autosave::default(), Project::new(), changed());
        assert_eq!(a.look(&p, &saved, 0.0, 60.0), Next::Nothing, "nowhere to write");
        a.start(h.clone());
        assert_eq!(a.look(&saved, &saved, 0.0, 60.0), Next::Nothing);
        assert_eq!(a.look(&p, &saved, 0.5, 60.0), Next::Wait(0.5), "compared once a second");
        assert_eq!(a.look(&p, &saved, 10.0, 60.0), Next::Wait(60.0));
        assert_eq!(a.look(&p, &saved, 40.0, 60.0), Next::Wait(30.0));
        assert_eq!(a.look(&p, &saved, 70.0, 60.0), Next::Copy);
        a.write(p.clone(), p.clone(), None, 70.0).unwrap();
        assert_eq!(a.look(&p, &saved, 71.0, 60.0), Next::Wait(0.5), "one write at a time");
        wait(&mut a).unwrap();
        assert_eq!(a.look(&p, &saved, 200.0, 60.0), Next::Nothing, "that copy is up to date");
        let mut q = p.clone();
        q.fps = 12.0;
        assert_eq!(a.look(&q, &saved, 300.0, 60.0), Next::Wait(60.0));
        // Undone back to the saved scene: nothing left to recover.
        assert_eq!(a.look(&saved, &saved, 310.0, 60.0), Next::Nothing);
        assert!(a.last.is_none());
        a.close();
        assert_eq!(std::fs::read_dir(&h).unwrap().count(), 0, "a proper close leaves nothing");
        std::fs::remove_dir_all(h).unwrap();
    }
    #[test]
    fn a_crash_leaves_its_copy_and_a_running_app_is_left_alone() {
        let h = home("crash");
        let p = changed();
        let mut a = Autosave::default();
        a.start(h.clone());
        a.write(p.clone(), p.clone(), None, 0.0).unwrap();
        wait(&mut a).unwrap();
        assert!(scan(&h).is_empty(), "still running");
        drop(a); // The system lets the lock go, as when the app is killed.
        let mut b = Autosave::default();
        b.start(h.clone());
        assert_eq!((b.found.len(), b.found[0].name.as_str(), b.found[0].path.clone()), (1, "Walk", None));
        let f = b.found[0].clone();
        assert!(io::load(&f.file()).unwrap().levels.values().any(|l| !l.drawings.is_empty()));
        // Taken over, it is still there should this app crash too.
        b.adopt(&f, p).unwrap();
        assert!(b.found.is_empty() && !f.dir.exists());
        drop(b);
        let mut c = Autosave::default();
        c.start(h.clone());
        assert_eq!(c.found.len(), 1);
        let f = c.found[0].clone();
        c.forget(&f);
        assert!(c.found.is_empty() && scan(&h).is_empty());
        std::fs::remove_dir_all(h).unwrap();
    }
    #[test]
    fn a_save_cancels_the_copy_being_written() {
        let h = home("cancel");
        let p = changed();
        let mut a = Autosave::default();
        a.start(h.clone());
        a.write(p.clone(), p.clone(), None, 0.0).unwrap();
        let thread = a.job.take().unwrap().0;
        a.clear();
        thread.join().unwrap().unwrap();
        let own = a.own.as_ref().unwrap().0.clone();
        let left: Vec<_> = std::fs::read_dir(&own).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, [LOCK]);
        a.close();
        std::fs::remove_dir_all(h).unwrap();
    }
    #[test]
    fn a_file_saved_since_is_not_the_target() {
        let h = home("target");
        std::fs::create_dir_all(&h).unwrap();
        let file = h.join("a.anm");
        std::fs::write(&file, "x").unwrap();
        let at = std::fs::metadata(&file).unwrap().modified().unwrap();
        let mut f = Found { dir: h.clone(), name: "a".into(), path: Some(file.clone()), when: at + Duration::from_secs(5) };
        assert_eq!(f.target(), Some(file));
        f.when = at - Duration::from_secs(5);
        assert_eq!(f.target(), None);
        f.path = Some(h.join("gone.anm"));
        assert_eq!(f.target(), None);
        std::fs::remove_dir_all(h).unwrap();
    }
    #[test]
    #[ignore]
    fn how_long_a_copy_takes() {
        let h = home("time");
        let mut p = Project::new();
        (p.width, p.height) = (1920, 1080);
        for f in 0..40 {
            p.new_drawing(0, f);
            if let Some(r) = p.drawing_mut(0, f).and_then(|d| d.edit_raster()) {
                // Strokes over a tenth of the picture.
                for y in (0..r.h).step_by(30) { for t in 0..3 { for x in 0..r.w { let i = (((y + t) * r.w + x) * 4) as usize; let a = ((x * 7 + f as u32) % 256) as u8; if i + 3 < r.px.len() { r.px.edit()[i..i + 4].copy_from_slice(&[0, 0, 0, a]) } } } }
            }
        }
        let mut a = Autosave::default();
        a.start(h.clone());
        let t = std::time::Instant::now();
        a.write(p.clone(), p, None, 0.0).unwrap();
        let main = t.elapsed();
        wait(&mut a).unwrap();
        println!("40 drawings: {main:?} on the interface, {:?} in the background", t.elapsed());
        a.close();
        std::fs::remove_dir_all(h).unwrap();
    }
}
