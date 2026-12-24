# Android packaging

From `rust-preview`, run `python android/build.py` for the existing debug-signed
preview. This packages previously compiled JNI libraries; it does not compile
Rust. Requires Windows, Android SDK build-tools 36.1.0/platform android-36 and
JDK (`ANDROID_HOME`/`JAVA_HOME`, or the script's installed-tool defaults).
Supply both `android/libs/{arm64-v8a,x86_64}/libclaudex_phone.so` from the matching
source build and the existing `~/.android/debug.keystore` for debug mode.

A clean checkout fetches ZXing core 3.5.4 from Maven Central over HTTPS **only if
its JAR is absent**. It verifies pinned SHA-256
`71de5d89341b5fcf5dd89da7f44e84d825d0e084cdf3ec77c9abe26b0f0ceb13`
before publishing the download or invoking javac. An existing valid JAR needs no
network. An existing corrupt JAR fails rather than silently replacing it; inspect
it and explicitly remove it before retrying. The binary and temporary downloads
are ignored by Git. License and attribution remain in APK assets; upstream
coordinates and license details are in `deps/README.md`.

## Explicit release signing

Set `CLAUDEX_ANDROID_KS_PASS` and `CLAUDEX_ANDROID_KEY_PASS` privately in the
build environment, then use:

```powershell
python android/build.py --release --version-code 30 --version-name 0.2.0 --keystore C:/private/claudex-upload.jks --key-alias claudex-upload
```

The version name must match the application Cargo.toml. Choose a
monotonically increasing Android version code after checking published releases.
Release mode requires all four arguments plus both password environment values;
it refuses the default Android debug keystore/alias. Passwords are passed through
apksigner's `env:` mechanism, never in command arguments or build output. Keep
keystores outside the checkout. The operator must supply and verify the intended
production/upload certificate; the script cannot identify an arbitrary key's
ownership. No key is created, rotated, or selected automatically.

Outputs are `android/out/Claudex-Rust-debug.apk` or
`android/out/Claudex-android.apk`. Both are zipaligned for 16 KiB and checked
with apksigner. This script produces an APK, not an AAB, and does not install,
upload, or publish it. Before distribution, independently inspect the version,
certificate, merged manifest, packaged JNI provenance and actual device behavior.

Release builds use application ID `com.riseon.cockdex` and asset name
`Claudex-android.apk`. Debug builds keep `com.riseon.cockdex.rust` for
side-by-side testing. The Java/JNI class namespace stays unchanged.
No legacy preferences or pairing secrets are imported.

## In-app updates

Production-signed builds check GitHub releases and the Rust manifest after 15 seconds in the foreground and every six hours while foregrounded. Installed tags marked as prereleases can discover newer previews as well as stable builds. Unknown numeric tags default to stable. The separate debug package cannot install a production update. On user
request it downloads the APK into private storage, compares length and SHA-256,
and checks the installed application ID, current signing certificates, advertised
version and increasing version code. It checks the staged file again before
granting the Android installer read access to that file. The system handles
permission and installation. A cancelled install can be retried without a new
download. No legacy preferences or pairing keys are imported.

## Interrupted transfer check

To exercise the existing Android acceptance flow with lost upload responses,
set `CLAUDEX_QA_DROP_UPLOAD_ACK=1` for `python -B android/qa.py` only.
The loopback byte-counting proxy discards the replies for both large file
requests after they reach the isolated Rust host. The original fixture still
requires one chat send and exact bytes. It additionally verifies that the
two chunks were the only large requests, with a single ready file and no
partial file. This mode exercises the socket transport, not WAN performance.
