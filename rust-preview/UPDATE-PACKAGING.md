# Offline Rust update manifest

`package-update-manifest.py` (Python 3.11+) validates already-built local assets and
creates a new `Claudex-update.json`. It does not build, execute packaged apps,
contact GitHub, sign, install, upload, or publish anything. Output matches
`src/updates.rs` and Android `ReleaseCheck.java`: schema 1, engine `rust`,
`version`, `tag`, and packages containing target/name/SHA-256/byte size.

Use a stable shared `X.Y.Z` version; numeric tags can also be marked as GitHub prereleases. A release installation follows the preview channel only when its own tag is a published prerelease. Stable or unrecognized numeric installations skip previews. Both channels require a newer version and a matching Rust manifest.
The version must match `Cargo.toml`, every macOS bundle plist and the APK's
compiled manifest. The current source Cargo/macOS package version is **0.2.6**;
the default Android build is **0.2.6-preview**, package
`com.riseon.cockdex.rust`, signed with the debug key. That default APK is **not**
eligible. `android/build.py --release` produces `Claudex-android.apk` with
package `com.riseon.cockdex`, explicit version/code and production signing.

Example (PowerShell; use actual paths and your approved certificate digest):

```powershell
python -B package-update-manifest.py --version 0.2.6 `
  --package windows-x64=target/packages/Claudex-windows-x64.zip `
  --windows-exe target/release/claudex-preview.exe `
  --package android=android/out/Claudex-android.apk `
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

Windows packaging embeds file and product versions. This tool checks both,
the Cargo source version and byte-compares the ZIP's PE to the explicitly supplied
release executable and its companion `claudex-desktop-relay.exe` from the same target directory. It cannot prove that executable was compiled from current
Cargo source; keep the release build/provenance receipt alongside it. macOS CPU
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
