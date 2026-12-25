# Offline Rust update manifest

`package-update-manifest.py` (Python 3.11+) validates already-built local assets and
creates a new `Claudex-update.json`. It does not build, execute packaged apps,
contact GitHub, sign, install, upload, or publish anything. Output matches
`src/updates.rs` and Android `ReleaseCheck.java`: schema 1, engine `rust`,
`version`, `tag`, and packages containing target/name/SHA-256/byte size.

Use a stable shared `X.Y.Z` version; numeric tags can also be marked as GitHub prereleases. A release installation follows the preview channel only when its own tag is a published prerelease. Stable or unrecognized numeric installations skip previews. Both channels require a newer version and a matching Rust manifest.
The version must match `native-ui/Cargo.toml`, the macOS bundle's plist and the
APK's manifest (`android/native-gradle/app.gradle`). The packages come from
`package-native-windows.py`, `package-native-macos.sh` and
`android/package_native_fcm.py --signing-config <private file>`; the APK used
for trying things out is debug-signed and refused here.

Example (PowerShell; use actual paths and your approved certificate digest):

```powershell
python -B package-update-manifest.py --version 0.3.0 `
  --package windows-x64=native-ui/target/packages/Claudex-windows-x64.zip `
  --windows-exe native-ui/target/release/claudex-native-ui.exe `
  --package android=android/native-gradle/.generated/artifacts/Claudex-android.apk `
  --aapt C:/Android/Sdk/build-tools/36.1.0/aapt.exe `
  --apksigner-jar C:/Android/Sdk/build-tools/36.1.0/lib/apksigner.jar `
  --java C:/Java/bin/java.exe `
  --android-signer-sha256 YOUR_APPROVED_CERTIFICATE_SHA256 `
  --output staging/Claudex-update.json
```

Create the output parent directory first. The output must not exist. Supply any
subset of targets, once each: `windows-x64`, `macos-arm64`, `macos-x64`, `android`.
Filenames must exactly match the existing packaging scripts/updaters. Missing
platforms are simply unavailable in that release. Add macOS assets via e.g.
`--package macos-arm64=staging/Claudex-macos-arm64.zip`.

The Windows executable tells its version in its resources. This tool checks it
against the requested one and byte-compares the ZIP's PE to the explicitly
supplied release executable. It cannot prove that executable was compiled from
the current source. macOS CPU
and plist identity/version are inspected without extracting/executing the app.
Android checks compiled package/versionCode/versionName, rejects debuggable and
Android Debug certificates, and verifies APK signing against the operator's
approved production signer digest. Certificate continuity with an installed
phone is the release owner's responsibility; this tool never connects a device.

The printed SHA-256 belongs to the generated manifest. Preserve assets unchanged
after generation. Before publishing, independently compare every uploaded
GitHub asset's `size` and `digest: sha256:...` with this manifest, and the
manifest's own GitHub digest with the printed value. Both updaters require those
GitHub-provided digests and the exact repository/tag asset URL. Creating this
manifest does not establish GitHub readback or release readiness.
