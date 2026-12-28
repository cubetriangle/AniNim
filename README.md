# AniNim

AniNim is a 2D animation studio for Windows, written in Rust. It combines the Xsheet and exposure logic of Tahoma2D, an interface inspired by Blender, and brushes inspired by Procreate.

![Drawing in AniNim](doc-images/interface.png)

- **Draw** with 33 textured brushes, pen pressure and tilt, on raster, palette-based or vector layers. Procreate and Photoshop brushes can be imported.
- **Animate** with a timeline, an Xsheet, onion skin, loops, a skeleton and a full curve editor.
- **Compose** with nodes, blend modes and effects, and add your own in Python or Lua.
- **Export** to MP4, ProRes, WebM, GIF or image sequences, and open Tahoma2D and OpenToonz scenes.

![The node compositor](doc-images/compositeur.png)

## Try it

Download the latest version from the [Releases](../../releases) page and run `AniNim-…-setup.exe`. It needs 64-bit Windows 10 or later, but no administrator rights. The installer is not signed, so Windows may warn about an unknown publisher. [ffmpeg](https://ffmpeg.org) is only needed for video, sound, JPEG and TIFF import, and for video and JPEG export.

The full manual is in [DOCUMENTATION.html](DOCUMENTATION.html) (in French): download the project and open the file in a browser.

## Build it

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```
cd app
cargo build --release
```

Without Visual Studio:

```
powershell -ExecutionPolicy Bypass -File app\build-gnullvm.ps1
```

The app is then `app/target/release/AniNim.exe`. AniNim finds the supplied add-ons when the `addons` folder is beside it, or beside the folder it is in.

To make the installer, with [NSIS](https://nsis.sourceforge.io) 3:

```
makensis installer/aninim.nsi
```

## License

AniNim is free software under the [GNU General Public License](LICENSE), version 3 or later.

It includes icons from Blender (GNU GPL) and Tahoma2D (BSD 3-Clause), and the Inter font (SIL OFL 1.1). See [LICENSES.md](app/assets/LICENSES.md).
