#!/usr/bin/env bash
# Arma «Al Toque.app» con el programa ya compilado, sin firmar todavía.
#
#   macos-app.sh <programa> <versión> <carpeta>     deja <carpeta>/Al Toque.app y <carpeta>/altoque.icns
set -euo pipefail
program=$1 version=$2 out=$3
app="$out/Al Toque.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources/es.lproj" "$app/Resources/en.lproj"

icons=$(mktemp -d)/altoque.iconset
mkdir "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size branding/altoque-1024.png --out "$icons/icon_${size}x${size}.png" > /dev/null
  sips -z $((size * 2)) $((size * 2)) branding/altoque-1024.png --out "$icons/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$icons" -o "$out/altoque.icns"

cp "$program" "$app/MacOS/AlToque"
cp "$out/altoque.icns" "$app/Resources/"
# Lo que dice macOS al pedir permiso para usar la red local.
echo 'NSLocalNetworkUsageDescription = "Para encontrar a tus compañeros y pasarles archivos directamente.";' > "$app/Resources/es.lproj/InfoPlist.strings"
echo 'NSLocalNetworkUsageDescription = "To find your contacts and send them files directly.";' > "$app/Resources/en.lproj/InfoPlist.strings"
cat > "$app/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Al Toque</string>
  <key>CFBundleDisplayName</key><string>Al Toque</string>
  <key>CFBundleIdentifier</key><string>com.krostgames.altoque</string>
  <key>CFBundleExecutable</key><string>AlToque</string>
  <key>CFBundleIconFile</key><string>altoque</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>es</string><string>en</string></array>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>© 2026 KrostGames • Eduardo Mogollon Salcedo</string>
  <key>NSLocalNetworkUsageDescription</key><string>To find your contacts and send them files directly.</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Info.plist" "$app"/Resources/*.lproj/InfoPlist.strings
