# Native Android shell (opt-in)

This preview contains a small, real Android Canvas surface backed by a Rust
JNI snapshot. It is intentionally not the launcher: `MainActivity` keeps the
existing WebView route until the native screens cover pairing, history,
composer, attachments and notifications.

The shell is isolated in `NativeShellActivity` and is not exported. A local
debug/instrumentation test can launch it explicitly:

```text
adb shell am start -n com.riseon.cockdex.rust/.NativeShellActivity
```

It draws the title, pairing card and inbox card using Android `Canvas`, with
Vietnamese text and an accessibility content description. The initial strings
come from `Java_com_riseon_cockdex_rust_NativeShellActivity_nativeShellSnapshot`
in `phone/src/lib.rs`; no WebView or HTML asset is used by this activity.

This is an architecture slice, not a claim that the full Android app is
native. The next migration slices should replace one screen at a time and
reuse the existing JNI/PeerLink state boundary. The production launcher and
all existing WebView behavior remain unchanged in this step.

## Separate native preview

Use this build when the phone already has a signed Claudex install. Run from
`rust-preview` after compiling both Rust ABIs with cargo-ndk.

```sh
python android/package_native_preview.py
python native-ui/tools/qa_mirror.py --offline-only --verify-artifact-only
```

The APK is `android/native-gradle/.generated/preview-artifacts/Claudex-preview.apk`.
Its launcher reads **Claudex Preview**. Its application ID is
`com.riseon.cockdex.nativepreview`. It has its own data, pairing, notifications,
providers and bubble tasks. The Java namespace and JNI symbols stay unchanged.
The preview includes the native video player and omits Firebase messaging, the
Firebase client file and the package installer permission. It can connect over
PeerLink after independent pairing. Neither command contacts the phone.

The full build continues to use `python android/package_native.py` with a
Firebase client file. Only that entry point accepts production signing options.
Its normal debug APK uses the production package ID, so it cannot coexist with
the signed install. Keep it separate from the side-by-side QA build.
