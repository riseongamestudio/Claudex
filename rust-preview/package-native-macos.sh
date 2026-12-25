#!/bin/sh
set -eu
cd "$(dirname "$0")"
[ "$(uname -s)" = Darwin ] || { echo 'native macOS packaging requires a macOS host.' >&2; exit 1; }
target="$(rustc -vV | sed -n 's/^host: //p')"
case "$target" in
  aarch64-apple-darwin) arch=arm64 ;;
  x86_64-apple-darwin) arch=x64 ;;
  *) echo "unsupported host $target" >&2; exit 1 ;;
esac
target_dir="${CARGO_TARGET_DIR:-$PWD/native-ui/target}"
icon_source="$PWD/assets/claudex-macos.png"
[ -f "$icon_source" ] || { echo "missing macOS icon: $icon_source" >&2; exit 1; }
icon_width="$(sips -g pixelWidth "$icon_source" | awk '/pixelWidth:/ {print $2}')"
icon_height="$(sips -g pixelHeight "$icon_source" | awk '/pixelHeight:/ {print $2}')"
[ "$icon_width" = 1024 ] && [ "$icon_height" = 1024 ] || {
  echo 'assets/claudex-macos.png must be the 1024x1024 transparent padded icon.' >&2; exit 1;
}
mkdir -p "$target_dir"
# Eight compilers at once leave a 16 GB Mac short of memory.
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
# The program is given to others: it does not carry where it was built.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
version="$(tr -d '\r' < native-ui/Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)"
cargo fmt --manifest-path native-ui/Cargo.toml -- --check
cargo test --manifest-path native-ui/Cargo.toml --locked
# Carried inside the app, which puts it in place when asked to.
cargo test --release --manifest-path relay-host/Cargo.toml --locked --target-dir "$target_dir/relay"
cargo build --release --manifest-path relay-host/Cargo.toml --locked --target-dir "$target_dir/relay"
export CLAUDEX_RELAY="$target_dir/relay/release/cockdex-desktop-relay"
cargo build --release --manifest-path native-ui/Cargo.toml --locked --target "$target" --target-dir "$target_dir"
stage="$(mktemp -d "$target_dir/claudex-native.XXXXXXXX")"
app="$stage/Claudex.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
iconset="$stage/Claudex.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$icon_source" --out "$iconset/icon_${size}x${size}.png" >/dev/null
  retina=$((size * 2))
  sips -z "$retina" "$retina" "$icon_source" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Claudex.icns"
cp "$target_dir/$target/release/claudex-native-ui" "$app/Contents/MacOS/Claudex"
chmod 755 "$app/Contents/MacOS/Claudex"
# Original synthesized tones, generated locally rather than redistributing OS sounds.
# UserNotifications plays these through the user's normal notification sound settings.
python3 - "$app/Contents/Resources" <<'PY'
import math
import pathlib
import struct
import sys

root = pathlib.Path(sys.argv[1])
rate = 44100

def write_tone(name, duration, notes):
    count = round(duration * rate)
    samples = []
    for index in range(count):
        t = index / rate
        value = 0.0
        for start, length, frequency, amplitude in notes:
            age = t - start
            if 0 <= age < length:
                attack = min(1.0, age / 0.012)
                tail = min(1.0, (length - age) / 0.035)
                envelope = attack * tail * math.exp(-4 * age / length)
                value += amplitude * envelope * math.sin(2 * math.pi * frequency * age)
        samples.append(round(max(-1.0, min(1.0, value)) * 32767))
    pcm = struct.pack('>' + 'h' * count, *samples)
    # AIFF COMM: mono signed 16-bit PCM, 44100 encoded as IEEE 80-bit extended.
    comm = struct.pack('>hIh', 1, count, 16) + bytes.fromhex('400eac44000000000000')
    sound = struct.pack('>II', 0, 0) + pcm
    chunks = b'COMM' + struct.pack('>I', len(comm)) + comm
    chunks += b'SSND' + struct.pack('>I', len(sound)) + sound
    (root / name).write_bytes(b'FORM' + struct.pack('>I', 4 + len(chunks)) + b'AIFF' + chunks)

# Completion is a quiet short rising chime. Questions have two separated,
# brighter pulses so they are identifiable without looking at the screen.
write_tone('ClaudexComplete.aiff', 0.34, [(0, 0.22, 660, .18), (.085, .25, 880, .14)])
write_tone('ClaudexQuestion.aiff', 0.64, [(0, .23, 1046.5, .22), (.29, .32, 1318.5, .22)])
PY
# A source snapshot has the project's own files beside these, a checkout above.
if [ -f LICENSE ]; then top=.; else top=..; fi
cp "$top/LICENSE" "$app/Contents/Resources/LICENSE.txt"
cp "$top/README.md" "$app/Contents/Resources/README.md"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Claudex</string>
<key>CFBundleDisplayName</key><string>Claudex</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIdentifier</key><string>com.riseon.cockdex</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleExecutable</key><string>Claudex</string>
<key>CFBundleIconFile</key><string>Claudex.icns</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
out="$target_dir/Claudex-native-macos-$arch.zip"
ditto -c -k --keepParent "$app" "$out"
shasum -a 256 "$out" | tee "$out.sha256"
