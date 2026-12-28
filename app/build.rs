//! Gives `AniNim.exe` its icons and its name in Windows.
//!
//! Two SVGs are rasterised at the standard icon sizes: the colour app icon (icon group 1, which
//! Windows shows for the executable) and the black and white file icon (icon group 2, which the
//! file association points scenes at, as `AniNim.exe,-2`). Both are also written as `.ico` files
//! in OUT_DIR. The images and a version block naming the app go into a COFF object holding a
//! `.rsrc` section that the linker embeds. No resource compiler is needed: the GNU LLVM
//! toolchain has none, and lld takes a `.rsrc` section from any object it links.

#[path = "src/logo_pixels.rs"]
#[allow(dead_code)]
mod logo_pixels;

use std::path::PathBuf;

const NAME: &str = "AniNim";
const SIZES: [u32; 6] = [16, 32, 48, 64, 128, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/logo.svg");
    println!("cargo:rerun-if-changed=assets/app_icon.svg");
    println!("cargo:rerun-if-changed=assets/file_icon.svg");
    println!("cargo:rerun-if-changed=src/logo_pixels.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));

    // One image per size: 32-bit bitmaps for the small ones (read by every part of Windows),
    // PNG for 256.
    let images = |draw: fn(u32) -> Option<tiny_skia::Pixmap>| -> Vec<(u32, Vec<u8>)> {
        SIZES.iter().map(|&px| {
            let pm = draw(px).expect("the icon renders");
            (px, if px >= 256 { pm.encode_png().expect("png") } else { dib(&pm) })
        }).collect()
    };
    let (app, file) = (images(logo_pixels::app_icon), images(logo_pixels::file_icon));
    std::fs::write(out.join("aninim.ico"), ico(&app)).expect("write the .ico");
    std::fs::write(out.join("aninim-file.ico"), ico(&file)).expect("write the .ico");

    let version = env!("CARGO_PKG_VERSION");
    let mut res: Vec<(u16, u16, Vec<u8>)> = vec![];
    for (gid, (list, first)) in [(&app, 1u16), (&file, 1 + SIZES.len() as u16)].into_iter().enumerate() {
        res.extend(list.iter().enumerate().map(|(i, (_, data))| (3, first + i as u16, data.clone())));
        res.push((14, gid as u16 + 1, group(list, first)));
    }
    res.push((16, 1, version_info(version)));
    let obj = out.join("aninim-resources.o");
    std::fs::write(&obj, coff(&res)).expect("write the resource object");
    println!("cargo:rustc-link-arg-bins={}", obj.display());
}

fn dib(pm: &tiny_skia::Pixmap) -> Vec<u8> {
    let (w, h) = (pm.width(), pm.height());
    let mask_row = ((w + 31) / 32) * 4;
    let mut v = Vec::new();
    for x in [40u32, w, h * 2] { v.extend(x.to_le_bytes()) }
    v.extend(1u16.to_le_bytes());
    v.extend(32u16.to_le_bytes());
    for x in [0u32, w * h * 4 + mask_row * h, 0, 0, 0, 0] { v.extend(x.to_le_bytes()) }
    // Bottom-up rows of straight BGRA.
    for y in (0..h).rev() {
        for x in 0..w {
            let c = pm.pixel(x, y).unwrap().demultiply();
            v.extend([c.blue(), c.green(), c.red(), c.alpha()]);
        }
    }
    // The AND mask, all clear: the alpha channel does the work.
    v.extend(std::iter::repeat(0).take((mask_row * h) as usize));
    v
}

fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut v = Vec::new();
    for x in [0u16, 1, images.len() as u16] { v.extend(x.to_le_bytes()) }
    let mut at = 6 + 16 * images.len() as u32;
    for (px, data) in images {
        let s = if *px >= 256 { 0 } else { *px as u8 };
        v.extend([s, s, 0, 0]);
        v.extend(1u16.to_le_bytes());
        v.extend(32u16.to_le_bytes());
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(at.to_le_bytes());
        at += data.len() as u32;
    }
    for (_, data) in images { v.extend(data) }
    v
}

/// The icon group pointing at each RT_ICON by its id, numbered from `first`.
fn group(images: &[(u32, Vec<u8>)], first: u16) -> Vec<u8> {
    let mut v = Vec::new();
    for x in [0u16, 1, images.len() as u16] { v.extend(x.to_le_bytes()) }
    for (i, (px, data)) in images.iter().enumerate() {
        let s = if *px >= 256 { 0 } else { *px as u8 };
        v.extend([s, s, 0, 0]);
        v.extend(1u16.to_le_bytes());
        v.extend(32u16.to_le_bytes());
        v.extend((data.len() as u32).to_le_bytes());
        v.extend((first + i as u16).to_le_bytes());
    }
    v
}

fn utf16z(s: &str) -> Vec<u8> { s.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect() }
fn pad4(v: &mut Vec<u8>) { while v.len() % 4 != 0 { v.push(0) } }

/// One node of a version block: length, value length, type, key, value, children.
fn node(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut v = vec![0, 0];
    v.extend(value_len.to_le_bytes());
    v.extend((text as u16).to_le_bytes());
    v.extend(utf16z(key));
    pad4(&mut v);
    v.extend(value);
    for c in children { pad4(&mut v); v.extend(c) }
    let n = v.len() as u16;
    v[..2].copy_from_slice(&n.to_le_bytes());
    v
}

fn version_info(version: &str) -> Vec<u8> {
    let n: Vec<u16> = version.split('.').map(|p| p.parse().unwrap_or(0)).chain([0; 4]).take(4).collect();
    let (ms, ls) = (((n[0] as u32) << 16) | n[1] as u32, ((n[2] as u32) << 16) | n[3] as u32);
    let mut fixed = Vec::new();
    for x in [0xFEEF04BDu32, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0] { fixed.extend(x.to_le_bytes()) }
    let text = |k: &str, s: &str| { let val = utf16z(s); node(k, &val, (val.len() / 2) as u16, true, &[]) };
    let exe = format!("{NAME}.exe");
    let strings = [
        text("CompanyName", NAME), text("FileDescription", NAME), text("FileVersion", version),
        text("InternalName", NAME), text("OriginalFilename", &exe), text("ProductName", NAME), text("ProductVersion", version),
    ];
    let table = node("040904B0", &[], 0, true, &strings);
    let sfi = node("StringFileInfo", &[], 0, true, &[table]);
    let tr: Vec<u8> = [0x0409u16, 0x04B0].iter().flat_map(|c| c.to_le_bytes()).collect();
    let vfi = node("VarFileInfo", &[], 0, true, &[node("Translation", &tr, 4, false, &[])]);
    node("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[sfi, vfi])
}

/// A COFF object for x86-64 with one `.rsrc` section holding the resource tree:
/// type → id → language (US English) → data. Data addresses are image-relative, so each one
/// gets an ADDR32NB relocation against the section.
fn coff(res: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let mut types: Vec<u16> = res.iter().map(|r| r.0).collect();
    types.sort();
    types.dedup();
    let ids = |t: u16| { let mut v: Vec<&(u16, u16, Vec<u8>)> = res.iter().filter(|r| r.0 == t).collect(); v.sort_by_key(|r| r.1); v };
    let dir = |n: usize| 16 + 8 * n as u32;
    // Offsets of every part, laid out one after another.
    let root = 0u32;
    let mut at = dir(types.len());
    let mut type_at = vec![];
    for &t in &types { type_at.push(at); at += dir(ids(t).len()) }
    let mut name_at = vec![];
    for &t in &types { for _ in ids(t) { name_at.push(at); at += dir(1) } }
    let mut entry_at = vec![];
    for _ in 0..res.len() { entry_at.push(at); at += 16 }
    let mut data_at = vec![];
    let ordered: Vec<&(u16, u16, Vec<u8>)> = types.iter().flat_map(|&t| ids(t)).collect();
    for r in &ordered { at = (at + 7) & !7; data_at.push(at); at += r.2.len() as u32 }
    let size = ((at + 7) & !7) as usize;

    let mut s = vec![0u8; size];
    let put32 = |s: &mut Vec<u8>, o: u32, x: u32| s[o as usize..o as usize + 4].copy_from_slice(&x.to_le_bytes());
    let put_dir = |s: &mut Vec<u8>, o: u32, n: usize| s[o as usize + 14..o as usize + 16].copy_from_slice(&(n as u16).to_le_bytes());
    put_dir(&mut s, root, types.len());
    let mut k = 0;
    let mut relocs = vec![];
    for (ti, &t) in types.iter().enumerate() {
        put32(&mut s, root + 16 + 8 * ti as u32, t as u32);
        put32(&mut s, root + 20 + 8 * ti as u32, 0x8000_0000 | type_at[ti]);
        let list = ids(t);
        put_dir(&mut s, type_at[ti], list.len());
        for (ii, r) in list.iter().enumerate() {
            put32(&mut s, type_at[ti] + 16 + 8 * ii as u32, r.1 as u32);
            put32(&mut s, type_at[ti] + 20 + 8 * ii as u32, 0x8000_0000 | name_at[k]);
            put_dir(&mut s, name_at[k], 1);
            put32(&mut s, name_at[k] + 16, 0x0409);
            put32(&mut s, name_at[k] + 20, entry_at[k]);
            put32(&mut s, entry_at[k], data_at[k]);
            put32(&mut s, entry_at[k] + 4, r.2.len() as u32);
            relocs.push(entry_at[k]);
            let d = data_at[k] as usize;
            s[d..d + r.2.len()].copy_from_slice(&r.2);
            k += 1;
        }
    }

    let mut o = Vec::new();
    let raw_at = 20 + 40;
    let reloc_at = raw_at + size as u32;
    let sym_at = reloc_at + 10 * relocs.len() as u32;
    // File header.
    o.extend(0x8664u16.to_le_bytes());
    o.extend(1u16.to_le_bytes());
    o.extend(0u32.to_le_bytes());
    o.extend(sym_at.to_le_bytes());
    o.extend(1u32.to_le_bytes());
    o.extend(0u16.to_le_bytes());
    o.extend(0u16.to_le_bytes());
    // Section header.
    o.extend(*b".rsrc\0\0\0");
    for x in [0u32, 0, size as u32, raw_at, reloc_at, 0] { o.extend(x.to_le_bytes()) }
    o.extend((relocs.len() as u16).to_le_bytes());
    o.extend(0u16.to_le_bytes());
    o.extend(0x4000_0040u32.to_le_bytes());
    o.extend(&s);
    for r in relocs {
        o.extend(r.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(3u16.to_le_bytes());
    }
    // The section's symbol, then an empty string table.
    o.extend(*b".rsrc\0\0\0");
    o.extend(0u32.to_le_bytes());
    o.extend(1i16.to_le_bytes());
    o.extend(0u16.to_le_bytes());
    o.extend([3u8, 0]);
    o.extend(4u32.to_le_bytes());
    o
}
