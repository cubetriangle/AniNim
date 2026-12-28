//! Scene files in Windows: `.anm` (and the older `.t2rs`) open in AniNim with a double click and
//! show the black and white file icon kept in the executable (icon group 2).
//!
//! Everything is written for the current user only (`HKCU\Software\Classes`, no administrator
//! rights), and only when it differs from what is there, so moving the executable is followed at
//! its next start and an unchanged one writes nothing.

/// Scene extensions, the current one first.
pub const EXTENSIONS: [&str; 2] = ["anm", "t2rs"];
/// The kind of file the extensions point at.
pub const PROG_ID: &str = "AniNim.Scene";

/// Each key under the classes root and its default value, for an executable at `exe`.
pub fn entries(exe: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = EXTENSIONS.iter().map(|e| (format!(".{e}"), PROG_ID.to_string())).collect();
    v.push((PROG_ID.into(), "AniNim scene".into()));
    v.push((format!("{PROG_ID}\\DefaultIcon"), format!("\"{exe}\",-2")));
    v.push((format!("{PROG_ID}\\shell\\open\\command"), format!("\"{exe}\" \"%1\"")));
    v
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

    /// The default value of a key, if the key exists and holds text.
    fn read(root: &str, key: &str) -> Option<String> {
        let path = wide(&format!("{root}\\{key}"));
        let mut h: HKEY = std::ptr::null_mut();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut h) } != ERROR_SUCCESS { return None }
        let mut buf = vec![0u16; 1024];
        let (mut kind, mut len) = (0u32, (buf.len() * 2) as u32);
        let r = unsafe { RegQueryValueExW(h, std::ptr::null(), std::ptr::null(), &mut kind, buf.as_mut_ptr().cast(), &mut len) };
        unsafe { RegCloseKey(h) };
        if r != ERROR_SUCCESS || kind != REG_SZ { return None }
        let n = (len as usize / 2).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string())
    }
    fn write(root: &str, key: &str, value: &str) -> Result<(), String> {
        let path = wide(&format!("{root}\\{key}"));
        let mut h: HKEY = std::ptr::null_mut();
        let r = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, std::ptr::null(), &mut h, std::ptr::null_mut()) };
        if r != ERROR_SUCCESS { return Err(format!("registry key {key}: error {r}")) }
        let v = wide(value);
        let r = unsafe { RegSetValueExW(h, std::ptr::null(), 0, REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32) };
        unsafe { RegCloseKey(h) };
        if r != ERROR_SUCCESS { return Err(format!("registry value {key}: error {r}")) }
        Ok(())
    }
    fn delete(root: &str, key: &str) {
        let path = wide(&format!("{root}\\{key}"));
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr()) };
    }
    /// Write what differs; true when something was written.
    pub fn register_in(root: &str, exe: &str) -> Result<bool, String> {
        let mut changed = false;
        for (k, v) in super::entries(exe) {
            if read(root, &k).as_deref() != Some(v.as_str()) { write(root, &k, &v)?; changed = true }
        }
        Ok(changed)
    }
    /// Take back what `register_in` wrote, leaving extensions that now belong to another app.
    pub fn unregister_in(root: &str) -> bool {
        let mut changed = false;
        for e in super::EXTENSIONS {
            let k = format!(".{e}");
            if read(root, &k).as_deref() == Some(super::PROG_ID) { delete(root, &k); changed = true }
        }
        if read(root, super::PROG_ID).is_some() { delete(root, super::PROG_ID); changed = true }
        changed
    }
    /// Explorer redraws file icons.
    pub fn notify() { unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) } }
}

const CLASSES: &str = "Software\\Classes";

/// Point scene files at this executable. Release builds only: a test or debug build must not
/// take the files over.
pub fn register() -> Result<(), String> {
    if cfg!(debug_assertions) { return Ok(()) }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe = exe.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        if win::register_in(CLASSES, &exe)? { win::notify() }
    }
    Ok(())
}
/// Stop pointing scene files at AniNim.
pub fn unregister() {
    #[cfg(windows)]
    if win::unregister_in(CLASSES) { win::notify() }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn scenes_point_at_the_executable_and_its_file_icon() {
        use std::path::Path;
        assert!(crate::io::is_scene(Path::new("a.anm")) && crate::io::is_scene(Path::new("B.T2RS")) && !crate::io::is_scene(Path::new("a.png")));
        let e = entries(r"C:\Apps\AniNim.exe");
        assert!(e.contains(&(".anm".into(), PROG_ID.into())) && e.contains(&(".t2rs".into(), PROG_ID.into())));
        assert!(e.contains(&(format!("{PROG_ID}\\DefaultIcon"), r#""C:\Apps\AniNim.exe",-2"#.into())));
        assert!(e.contains(&(format!("{PROG_ID}\\shell\\open\\command"), r#""C:\Apps\AniNim.exe" "%1""#.into())));
        // Written once, then nothing to change, then taken back; in a key of its own.
        let root = format!("Software\\AniNimTest-{}", std::process::id());
        assert_eq!(win::register_in(&root, r"C:\A\AniNim.exe"), Ok(true));
        assert_eq!(win::register_in(&root, r"C:\A\AniNim.exe"), Ok(false));
        assert_eq!(win::register_in(&root, r"D:\B\AniNim.exe"), Ok(true), "a moved executable is followed");
        assert!(win::unregister_in(&root));
        assert!(!win::unregister_in(&root));
        let path: Vec<u16> = format!("{root}\0").encode_utf16().collect();
        unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(windows_sys::Win32::System::Registry::HKEY_CURRENT_USER, path.as_ptr()) };
    }
}
