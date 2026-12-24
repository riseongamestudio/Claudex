# Claudex native build

The native application is built from `native-ui/`. The legacy root package is
kept untouched while the native transport and production launcher contracts are
being connected.

Windows

```powershell
python -B package-native-windows.py
```

The verified package is written to `native-ui/target/packages/`.

Android

```powershell
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_SDK_ROOT = $env:ANDROID_HOME
$env:ANDROID_NDK_HOME = "$env:ANDROID_HOME\ndk\30.0.16248370"
$env:ANDROID_JAR = "$env:ANDROID_HOME\platforms\android-35\android.jar"
$env:JAVA_HOME = "C:\Program Files\Android\Android Studio\jbr"
$env:Path = "$env:JAVA_HOME\bin;$env:Path"
cargo ndk -t arm64-v8a -t x86_64 --platform 26 -o native-ui/target/android-libs build --lib --release --locked --manifest-path native-ui/Cargo.toml
python -B android/package_native.py
python -B native-ui/tools/qa_mirror.py --verify-artifact-only
```

The default package includes Firebase messaging and the native Slint entry point.
Set the next version in android/native-gradle/app.gradle before a new release.
The APK and receipt are in android/native-gradle/.generated/artifacts. Verify
the installed hash on the reserved Redmi and exercise chat, statistics and
notifications before distributing the same APK. The offline preview script
omits push and is for isolated development only.

macOS

Run `sh package-native-macos.sh` on a macOS host. Cross-building on Windows is
not evidence of a macOS runtime.
