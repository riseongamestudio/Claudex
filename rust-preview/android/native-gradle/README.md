# Isolated native Android + FCM packaging

From `rust-preview`, run `python android/package_native_fcm.py`. The default
build is offline and uses the existing Android Gradle wrapper, SDK/JDK,
Firebase client config, native libraries and debug signing key. Nothing is
installed, launched or registered for push by this command. `--online` permits
Gradle to resolve missing pinned build dependencies.

The packager stages only the production NativeActivity Java helpers and native
Slint libraries into ignored `.generated/`. It merges
`../native-push-manifest.xml` and compiles `../NativePushService.java`.
It refuses a final FCM artifact without that service. It never
copies sender credentials. The existing public client config is read from
`../../../android/app/google-services.json` (or `--client-config`) and staged in
the ignored project. No WebView/MainActivity source is included.

R8 keeps all Claudex application class/member names for Rust JNI and removes
unused transitive SDK code. The APK check rejects even WebView bytecode
references; AndroidX's unused legacy LinkifyCompat helper otherwise has one.

Version comes from `app.gradle`, package `com.riseon.cockdex`. This is debug-signed
using the same `~/.android/debug.keystore` as the prior native packager, so it
must not be described as a production-signed update. For the APK that is given
to others add `--signing-config <signing.properties>`, a private file outside
the project: the APK is then not debuggable, has the pinned production
certificate and is named `Claudex-android.apk`. Output and verified
provenance receipt are under `.generated/artifacts/`.

Both ABI libraries must match the Cargo release outputs and be newer than all
target-specific depfile inputs, Cargo manifests, build script and Slint sources.
The packager checks this before staging and again after Gradle. Actual APK
manifest/DEX gates retain FCM, paired notifications, widget, bubble, notification
click, QR pairing, document picker, sounds and media viewer. Packaged JNI inventory
and hashes must match current native outputs for both ABIs.

From `rust-preview`, local verification requires no device:

```powershell
python -B native-ui/tools/qa_mirror.py --verify-artifact-only
```

Device operations use the workstation-local `%LOCALAPPDATA%/Claudex/qa-device.json`.
Set `port` to the local ADB server port (5100 or 5037), `serial` to the hardware serial,
and `model` to the exact product model. For Wi-Fi, also set `transport` to the
authorized IP and port. No discovery or shared mirror fallback is performed.
Run `python -B native-ui/tools/qa_mirror.py` to verify the assignment.
Adding `--install` selects the full FCM APK by default. The existing `--fcm` flag remains an
equivalent explicit choice. Only `--offline-only` selects the preview APK that
omits Firebase push; it still checks native freshness and the other production
components. Never use that preview as the complete shipping artifact.
