#!/usr/bin/env bash
# Builds Pulse for Macs, on a Mac: dist/Pulse-<version>-mac.dmg with one Pulse.app for both kinds,
# Intel and Apple Silicon (M1 and later, A18 Pro).
#   installer/mac.sh            needs Xcode's command line tools and Rust
# Signed only for this file ("ad hoc", which Apple Silicon needs to start it at all), not by Apple:
# that takes a paid developer account. So macOS asks once before opening it: see the README.
set -euo pipefail
cd "$(dirname "$0")/.."
v=$(./bump-version.sh --show)
export MACOSX_DEPLOYMENT_TARGET=11.0
rustup target add aarch64-apple-darwin x86_64-apple-darwin
for t in aarch64 x86_64; do cargo build --release -p pulse-app --bin pulse --target $t-apple-darwin; done

rm -rf dist/mac; app=dist/mac/Pulse.app
mkdir -p $app/Contents/MacOS $app/Contents/Resources dist/icon.iconset
lipo -create -output $app/Contents/MacOS/pulse target/{aarch64,x86_64}-apple-darwin/release/pulse
cp LICENSE LEGAL.md $app/Contents/Resources/
for s in 16 32 128 256; do
  sips -z $s $s crates/pulse-app/icons/pulse.png --out dist/icon.iconset/icon_${s}x$s.png > /dev/null
  sips -z $((s * 2)) $((s * 2)) crates/pulse-app/icons/pulse.png --out dist/icon.iconset/icon_${s}x$s@2x.png > /dev/null
done
iconutil -c icns -o $app/Contents/Resources/pulse.icns dist/icon.iconset
cat > $app/Contents/Info.plist <<END
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Pulse</string>
  <key>CFBundleDisplayName</key><string>Pulse</string>
  <key>CFBundleIdentifier</key><string>app.pulse.desktop</string>
  <key>CFBundleExecutable</key><string>pulse</string>
  <key>CFBundleIconFile</key><string>pulse</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$v</string>
  <key>CFBundleVersion</key><string>$v</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Pulse syncs with Pulse on your phone over your Wi-Fi.</string>
</dict></plist>
END
codesign --force --sign - $app
ln -s /Applications dist/mac/Applications
# an opened Pulse disk image gets in the way of making a new one
hdiutil detach /Volumes/Pulse 2> /dev/null || true
# the size it picks itself is now and then too small for the app ("No space left"); the empty rest
# is compressed away. And it's "Resource busy" at times, and fine a moment later
size=$(($(du -sm dist/mac | cut -f1) + 50))
for try in 1 2 3 4 5; do
  hdiutil create -ov -size ${size}m -fs HFS+ -volname Pulse -srcfolder dist/mac -format UDZO "dist/Pulse-$v-mac.dmg" && break
  [ $try -lt 5 ] && sleep 5
done
ls -l dist/*.dmg
