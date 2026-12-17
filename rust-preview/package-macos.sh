#!/bin/sh
set -eu
cd "$(dirname "$0")"
[ "$(uname -s)" = Darwin ] || { echo 'macOS packaging requires a macOS host.' >&2; exit 1; }
target="$(rustc -vV | sed -n 's/^host: //p')"
case "$target" in aarch64-apple-darwin) arch=arm64;; x86_64-apple-darwin) arch=x64;; *) echo 'A native macOS Rust toolchain is required.' >&2; exit 1;; esac
# Resolve explicitly: Cargo config/environment may otherwise select another target.
target_dir="${CARGO_TARGET_DIR:-$PWD/target}"
mkdir -p "$target_dir"
target_dir="$(cd "$target_dir" && pwd)"
cargo build --locked --release --target "$target" --target-dir "$target_dir" -j "${COCKDEX_BUILD_JOBS:-2}"
cargo build --locked --release --manifest-path relay-host/Cargo.toml --target "$target" --target-dir "$target_dir" -j "${COCKDEX_BUILD_JOBS:-2}"
stage="$(mktemp -d "$target_dir/bundle.XXXXXXXX")"
app="$stage/Cockdex.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target_dir/$target/release/cockdex-preview" "$app/Contents/MacOS/Cockdex"
mkdir -p "$app/Contents/Helpers"
cp "$target_dir/$target/release/cockdex-desktop-relay" "$app/Contents/Helpers/CodexDesktopRelay"
chmod 755 "$app/Contents/MacOS/Cockdex" "$app/Contents/Helpers/CodexDesktopRelay"
codesign --force --sign - "$app/Contents/Helpers/CodexDesktopRelay"
codesign --verify --strict "$app/Contents/Helpers/CodexDesktopRelay"
cp ../LICENSE "$app/Contents/Resources/LICENSE.txt"
version="$(awk -F '"' '/^version = / { print $2; exit }' Cargo.toml)"
printf '%s\n' "$version" | grep -Eq '^[0-9]+[.][0-9]+[.][0-9]+$' || exit 1
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Cockdex</string>
<key>CFBundleDisplayName</key><string>Cockdex</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIdentifier</key><string>com.riseon.cockdex.rust</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleExecutable</key><string>Cockdex</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSLocalNetworkUsageDescription</key><string>Ghép nối với điện thoại của bạn trên mạng nội bộ.</string>
</dict></plist>
PLIST
if [ -f assets/cockdex.png ]; then
  iconset="$stage/Cockdex.iconset"
  mkdir -p "$iconset"
  for size in 16 32 128 256 512; do
    sips -s format png -z "$size" "$size" assets/cockdex.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -s format png -z "$double" "$double" assets/cockdex.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$iconset" -o "$app/Contents/Resources/Cockdex.icns"
  plutil -insert CFBundleIconFile -string Cockdex.icns "$app/Contents/Info.plist"
fi
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"
mkdir -p "$stage/smoke-home/.codex"
HOME="$stage/smoke-home" CODEX_HOME="$stage/smoke-home/.codex" COCKDEX_TEST_HOME="$stage/smoke-home" "$app/Contents/MacOS/Cockdex" --metrics-check
if [ -d /Applications/ChatGPT.app ] || [ -d /Applications/Codex.app ]; then
  if "$app/Contents/Helpers/CodexDesktopRelay" --check-desktop; then
    HOME="$stage/smoke-home" CODEX_HOME="$stage/smoke-home/.codex" "$app/Contents/Helpers/CodexDesktopRelay" --version
  else
    echo "No verified local Codex bundle for optional relay check" >&2
  fi
fi
out="$target_dir/Cockdex-macos-$arch.zip"
ditto -c -k --keepParent "$app" "$stage/package.zip"
mv "$stage/package.zip" "$out"
shasum -a 256 "$out" > "$out.sha256"
shasum -a 256 "$out"
