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
