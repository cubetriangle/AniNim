#!/bin/sh
# Makes dist/AniNim-<version>-mac.dmg on a Mac, from the builds of both kinds of Mac:
#     cargo build --release --target x86_64-apple-darwin      (Intel)
#     cargo build --release --target aarch64-apple-darwin     (Apple chip)
# The app is signed without an Apple account: it must be taken out of quarantine once installed
# ("Read me first.txt", on the disk image).
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' app/Cargo.toml | head -1)
work=dist/mac
app=$work/AniNim.app/Contents
rm -rf "$work"
mkdir -p "$app/MacOS" "$app/Resources"
lipo -create -output "$app/MacOS/AniNim" \
  app/target/x86_64-apple-darwin/release/AniNim app/target/aarch64-apple-darwin/release/AniNim
sed "s/@VERSION@/$version/g" installer/mac/Info.plist > "$app/Info.plist"
cp installer/mac/AniNim.icns "$app/Resources/"
cp -R addons LICENSE app/assets/LICENSES.md app/assets/licenses "$app/Resources/"
codesign --force --sign - "$work/AniNim.app"
codesign --verify --strict "$work/AniNim.app"
ln -s /Applications "$work/Applications"
cp "installer/mac/Read me first.txt" "$work/"
hdiutil create -volname AniNim -srcfolder "$work" -fs HFS+ -format UDZO -ov "dist/AniNim-$version-mac.dmg"
