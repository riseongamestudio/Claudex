#!/bin/sh
set -eu
cd "$(dirname "$0")"
[ "$(uname -s)" = Darwin ]
cargo build --locked --release -j 2
stage="$(mktemp -d "$PWD/target/bundle.XXXXXXXX")"
app="$stage/Cockdex Rust.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/cockdex-preview "$app/Contents/MacOS/CockdexRust"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Cockdex Rust</string>
<key>CFBundleDisplayName</key><string>Cockdex Rust</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIdentifier</key><string>com.riseon.cockdex.rust</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleExecutable</key><string>CockdexRust</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSLocalNetworkUsageDescription</key><string>Ghép nối với điện thoại của bạn trên mạng nội bộ.</string>
</dict></plist>
PLIST
if [ -f ../app/monitor.ico ]; then
  sips -s format icns ../app/monitor.ico --out "$app/Contents/Resources/Cockdex.icns" >/dev/null
  plutil -insert CFBundleIconFile -string Cockdex.icns "$app/Contents/Info.plist"
fi
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"
"$app/Contents/MacOS/CockdexRust" --metrics-check
out="$PWD/target/Cockdex-Rust-$(uname -m).zip"
ditto -c -k --keepParent "$app" "$out"
shasum -a 256 "$out"
