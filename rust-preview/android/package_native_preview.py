"""Package the native Slint Android application from the checked native-ui outputs."""
from pathlib import Path
import argparse, hashlib, json, os, re, shutil, subprocess, zipfile

PINNED_NDK = "30.0.16248370"
REQUIRED_LIBCXX_SYMBOL = "_ZNSt6__ndk113__hash_memoryEPKvm"
RELEASE_CERT_SHA256 = "7da537215de5e2af1bfbaa0f91708fd3baa464dc832af17fba90368e5ff2d2a5"

ROOT = Path(__file__).resolve().parent.parent
NATIVE = ROOT / "native-ui"
OUT = ROOT / "android" / "out" / "native"

def run(*args):
    subprocess.run([str(x) for x in args], check=True, cwd=ROOT)

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true", help="Sign with the existing pinned Claudex production identity")
    parser.add_argument("--signing-config", type=Path, help="Existing private signing.properties; never copied into the APK")
    parser.add_argument("--version-code", type=int, default=327)
    parser.add_argument("--version-name", default="0.3.27-native")
    args = parser.parse_args(argv)
    if args.version_code < 1:
        parser.error("--version-code must be positive")
    if args.release != (args.signing_config is not None):
        parser.error("--release and --signing-config must be supplied together")
    return args

def signing_options(args, java):
    if not args.release:
        return ["--ks", Path.home() / ".android/debug.keystore", "--ks-key-alias", "androiddebugkey", "--ks-pass", "pass:android"]
    # Match the existing private Claudex release wrappers. Passwords remain in
    # child environment variables and never enter command arguments/receipts.
    config = args.signing_config.resolve()
    values = dict(line.split("=", 1) for line in config.read_text(encoding="utf-8-sig").splitlines()
                  if "=" in line and not line.lstrip().startswith(("#", "!")))
    if any(not values.get(key) for key in ("storeFile", "storePassword", "keyAlias", "keyPassword")):
        raise SystemExit("release signing configuration is incomplete")
    store = Path(values["storeFile"].replace("\\:", ":").replace("\\\\", "\\"))
    if not store.is_absolute():
        store = config.parent / store
    if not store.is_file() or values["keyAlias"].lower() == "androiddebugkey":
        raise SystemExit("release signing requires the existing production keystore and alias")
    os.environ["CLAUDEX_ANDROID_KS_PASS"] = values["storePassword"]
    os.environ["CLAUDEX_ANDROID_KEY_PASS"] = values["keyPassword"]
    certificate = subprocess.run(
        [str(java.with_name("keytool.exe")), "-exportcert", "-keystore", str(store),
         "-alias", values["keyAlias"], "-storepass:env", "CLAUDEX_ANDROID_KS_PASS"],
        capture_output=True, timeout=30, cwd=ROOT,
    )
    if certificate.returncode or hashlib.sha256(certificate.stdout).hexdigest() != RELEASE_CERT_SHA256:
        raise SystemExit("release signing certificate does not match the pinned Claudex production certificate")
    return ["--ks", store, "--ks-key-alias", values["keyAlias"],
            "--ks-pass", "env:CLAUDEX_ANDROID_KS_PASS", "--key-pass", "env:CLAUDEX_ANDROID_KEY_PASS"]

def check_libcxx_symbol(nm, library):
    result = subprocess.run(
        [str(nm), "--defined-only", str(library)],
        check=True, capture_output=True, text=True, cwd=ROOT,
    )
    if REQUIRED_LIBCXX_SYMBOL not in result.stdout:
        raise SystemExit(f"{library} lacks {REQUIRED_LIBCXX_SYMBOL}")

def main():
    args = parse_args()
    sdk = Path(os.environ.get("ANDROID_HOME") or Path(os.environ["LOCALAPPDATA"]) / "Android/Sdk")
    # cargo-ndk's output is authoritative. Keep every ABI library it emits so
    # the APK cannot silently omit a transport/backend cdylib.
    abi_dirs = {
        "arm64-v8a": NATIVE / "target/android-libs/arm64-v8a",
        "x86_64": NATIVE / "target/android-libs/x86_64",
    }
    libraries = {}
    # Rust/Slint's Android cdylib uses the NDK shared C++ runtime. NativeActivity
    # loads the library before Rust starts, so omitting libc++_shared causes an
    # immediate UnsatisfiedLinkError even when install and `am start` succeed.
    ndk = sdk / "ndk" / PINNED_NDK
    ndk_value = os.environ.get("ANDROID_NDK_HOME") or os.environ.get("ANDROID_NDK_ROOT")
    if ndk_value and Path(ndk_value).resolve() != ndk.resolve():
        raise SystemExit(f"ANDROID_NDK_HOME must point to pinned NDK r30: {ndk}")
    if not ndk.is_dir():
        raise SystemExit(f"pinned Android NDK is missing: {ndk}")
    nm = ndk / "toolchains/llvm/prebuilt/windows-x86_64/bin/llvm-nm.exe"
    if not nm.is_file():
        raise SystemExit(f"pinned NDK llvm-nm is missing: {nm}")
    # NDK r30 is required for the exported __hash_memory symbol used by the
    # Android C++ ABI.  CI/local builds may provide only the two runtime files
    # through this explicit path to avoid selecting an older installed NDK.
    ndk_libs = ndk / "toolchains" / "llvm" / "prebuilt" / "windows-x86_64" / "sysroot" / "usr" / "lib"
    libcxx = {
        "arm64-v8a": ndk_libs / "aarch64-linux-android" / "libc++_shared.so",
        "x86_64": ndk_libs / "x86_64-linux-android" / "libc++_shared.so",
    }
    # Fail before signing if cargo-ndk wrote to a different output tree.
    inputs = [NATIVE / "Cargo.toml", NATIVE / "Cargo.lock", NATIVE / "build.rs",
              *sorted((NATIVE / "ui").rglob("*.slint"))]
    for abi, directory in abi_dirs.items():
        # Cargo records the exact target-specific source set. Desktop-only
        # changes must not invalidate a phone build, or hide stale shared code.
        triple = {"arm64-v8a": "aarch64-linux-android", "x86_64": "x86_64-linux-android"}[abi]
        built = NATIVE / "target" / triple / "release" / "libclaudex_native_ui.so"
        depfile = built.with_suffix(".d")
        line = depfile.read_text(encoding="utf-8").splitlines()[0]
        dependencies = [Path(item.replace("\\ ", " ")) for item in
                        re.split(r"(?<!\\) +", line.split(": ", 1)[1]) if item]
        if NATIVE / "src/lib.rs" not in dependencies:
            raise SystemExit(f"{abi} invalid Cargo input list: {depfile}")
        newest = max([*inputs, *dependencies], key=lambda f: f.stat().st_mtime_ns)
        # cargo-ndk may already copy libc++_shared.so into the output.  Add
        # the selected NDK copy exactly once below, so stale/duplicate ZIP
        # entries can never reach apksigner.
        entries = sorted(directory.glob("*.so"))
        entries = [entry for entry in entries if entry.name != "libc++_shared.so"]
        if not entries:
            raise SystemExit(f"missing cargo-ndk output for {abi}: {directory}. Build native-ui first")
        main = directory / "libclaudex_native_ui.so"
        if not main.is_file():
            raise SystemExit(f"missing Slint library for {abi}: {main}")
        if sha(main) != sha(built):
            raise SystemExit(f"{abi} output differs from Cargo build: {built}")
        if main.stat().st_mtime_ns < newest.stat().st_mtime_ns:
            raise SystemExit(f"{abi} native library is older than {newest}. Rebuild with -o native-ui/target/android-libs")
        if not libcxx[abi].is_file():
            raise SystemExit(f"missing NDK shared C++ runtime for {abi}: {libcxx[abi]}")
        check_libcxx_symbol(nm, libcxx[abi])
        libraries[abi] = entries + [libcxx[abi]]
    bt = sdk / "build-tools/36.1.0"
    api = sdk / "platforms/android-36/android.jar"
    java = Path(os.environ.get("JAVA_HOME") or Path(os.environ["ProgramFiles"]) / "Android/Android Studio/jbr") / "bin/java.exe"
    javac = java.with_name("javac.exe")
    signing = signing_options(args, java)
    d8 = bt / "d8.bat"
    java_source = ROOT / "android/app/src/main/java/com/riseon/cockdex/rust/NativeStatsWidgetV2.java"
    document_picker_source = ROOT / "android/app/src/main/java/com/riseon/cockdex/rust/NativeDocumentPickerActivity.java"
    notification_click_source = ROOT / "android/app/src/main/java/com/riseon/cockdex/rust/NativeNotificationClickActivity.java"
    qr_scanner_source = ROOT / "android/app/src/main/java/com/riseon/cockdex/rust/QrScannerActivity.java"
    qr_bridge_source = ROOT / "android/app/src/main/java/com/riseon/cockdex/rust/NativeQrBridge.java"
    media_activity_source = ROOT / "android/NativeMediaActivity.java"
    if not java_source.is_file():
        raise SystemExit(f"missing native widget source: {java_source}")
    if not document_picker_source.is_file():
        raise SystemExit(f"missing native document picker source: {document_picker_source}")
    if not notification_click_source.is_file():
        raise SystemExit(f"missing native notification click source: {notification_click_source}")
    if not qr_scanner_source.is_file() or not qr_bridge_source.is_file():
        raise SystemExit("missing native QR pairing sources")
    if not media_activity_source.is_file():
        raise SystemExit(f"missing native media activity source: {media_activity_source}")
    if not javac.is_file() or not d8.is_file():
        raise SystemExit(f"native widget toolchain unavailable: javac={javac}, d8={d8}")
    # d8.bat requires JAVA_HOME even when javac/apksigner use an explicit JDK.
    os.environ.setdefault("JAVA_HOME", str(java.parent.parent))
    OUT.mkdir(parents=True, exist_ok=True)
    java_build = OUT / "native-widget-classes"
    dex_build = OUT / "native-widget-dex"
    generated_java = OUT / "native-widget-r"
    shutil.rmtree(java_build, ignore_errors=True)
    shutil.rmtree(dex_build, ignore_errors=True)
    shutil.rmtree(generated_java, ignore_errors=True)
    java_build.mkdir(parents=True, exist_ok=True)
    dex_build.mkdir(parents=True, exist_ok=True)
    generated_java.mkdir(parents=True, exist_ok=True)
    # The native package is the production entrypoint.  It deliberately uses
    # NativeActivity and the Slint cdylib instead of the legacy WebView/MainActivity.
    manifest = ROOT / "android" / "native-production-manifest.xml"
    unsigned = OUT / "unsigned.apk"
    aligned = OUT / "aligned.apk"
    apk = OUT / "Claudex.apk"
    # Rebuild from a clean archive.  Appending native libraries to a previous
    # unsigned APK creates duplicate ZIP entries and makes apksigner reject it.
    for stale in (unsigned, aligned, apk):
        stale.unlink(missing_ok=True)
    # Package the native app icon and resource table without adding the legacy
    # WebView classes. The previous native package had an empty label/icon in
    # Android badging because it linked only the manifest.
    resource_zip = OUT / "native-resources.zip"
    run(bt / "aapt2.exe", "compile", "--dir", ROOT / "android/app/src/main/res", "-o", resource_zip)
    run(bt / "aapt2.exe", "link", "-I", api, "--manifest", manifest, "--java", generated_java,
        "--version-code", str(args.version_code), "--version-name", args.version_name,
        "-o", unsigned, resource_zip)
    generated_sources = sorted(generated_java.rglob("*.java"))
    if not generated_sources:
        raise SystemExit(f"aapt2 produced no R.java sources: {generated_java}")
    zxing = ROOT / "android/deps/zxing-core-3.5.4.jar"
    if not zxing.is_file():
        raise SystemExit(f"missing pinned ZXing dependency: {zxing}")
    java_classpath = os.pathsep.join(map(str, [api, zxing]))
    run(javac, "-source", "8", "-target", "8", "-classpath", java_classpath, "-d", java_build, *generated_sources, java_source, document_picker_source, notification_click_source, qr_scanner_source, qr_bridge_source, media_activity_source, ROOT / "android/ClaudexApplication.java", ROOT / "android/NativeBubbleBridge.java", ROOT / "android/ConversationBrand.java", ROOT / "android/NativeBubbleChatActivity.java", ROOT / "android/NoticeService.java", ROOT / "android/app/src/main/java/com/riseon/cockdex/rust/NoticeSounds.java", ROOT / "android/app/src/main/java/com/riseon/cockdex/rust/NativeStatsWidget.java")
    class_files = sorted(java_build.rglob("*.class"))
    if not class_files:
        raise SystemExit("javac produced no native widget classes")
    run(d8, "--lib", api, "--min-api", "26", "--output", dex_build, zxing, *class_files)
    dex = dex_build / "classes.dex"
    if not dex.is_file():
        raise SystemExit(f"d8 produced no dex: {dex}")
    with zipfile.ZipFile(unsigned, "a") as z:
        for abi, entries in libraries.items():
            for library in entries:
                z.write(library, f"lib/{abi}/{library.name}")
        z.write(dex, "classes.dex")
    run(bt / "zipalign.exe", "-f", "-P", "16", "4", unsigned, aligned)
    run(java, "-jar", bt / "lib/apksigner.jar", "sign", *signing, "--out", apk, aligned)
    verified = subprocess.run(
        [str(java), "-jar", str(bt / "lib/apksigner.jar"), "verify", "--verbose", "--print-certs", str(apk)],
        check=True, capture_output=True, text=True, timeout=60, cwd=ROOT,
    )
    certificates = re.findall(r"^Signer #\d+ certificate SHA-256 digest: ([0-9a-fA-F]+)$", verified.stdout, re.MULTILINE)
    if not certificates or (args.release and [value.lower() for value in certificates] != [RELEASE_CERT_SHA256]):
        apk.unlink(missing_ok=True)
        raise SystemExit("APK signer verification failed; artifact removed")
    with zipfile.ZipFile(apk) as signed:
        for abi, directory in abi_dirs.items():
            name = f"lib/{abi}/libclaudex_native_ui.so"
            if signed.namelist().count(name) != 1 or hashlib.sha256(signed.read(name)).hexdigest() != sha(directory / "libclaudex_native_ui.so"):
                raise SystemExit(f"Packaged native library mismatch: {name}")
    receipt = {
        "artifact": str(apk), "sha256": sha(apk), "bytes": apk.stat().st_size,
        "renderer": "Slint native", "activity": "android.app.NativeActivity",
        "signing": {"mode": "release" if args.release else "debug", "certificate_sha256": certificates[0].lower()},
        "ndk": {
            "version": PINNED_NDK,
            "libcxx_symbol": REQUIRED_LIBCXX_SYMBOL,
            "libcxx_runtime": str(ndk_libs),
        },
        "abi": {
            abi: {
                "libraries": [
                    {"path": str(library), "sha256": sha(library), "bytes": library.stat().st_size}
                    for library in entries
                ]
            }
            for abi, entries in libraries.items()
        },
        "production_launcher": True,
        "launcher": "android.app.NativeActivity",
        "native_widget": {
            "class": "com.riseon.cockdex.rust.NativeStatsWidgetV2",
            "dex_sha256": sha(dex),
            "dex_bytes": dex.stat().st_size,
            "snapshot": "files/cockdex-stats.json",
        },
        "document_picker": {
            "activity": "com.riseon.cockdex.rust.NativeDocumentPickerActivity",
            "exported": False,
            "copy_root": "files/native-picker",
            "state_file": "files/cockdex-document-picker.json",
            "jni_api": "native-ui/src/android_files.rs::select/poll",
        },
        "webview": False,
        "media_viewer": {
            "activity": "com.riseon.cockdex.NativeMediaActivity",
            "video_controls": ["seek", "position", "play_pause", "fullscreen", "back"],
            "thumbnail": "ClaudexApplication.mediaThumbnail(path, video, maxEdge)",
            "private_storage_only": True,
            "image_encoding": "PNG",
        },
        "e2e": "not run by this packager",
    }
    (OUT / "receipt.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding="utf-8")
    print(apk, receipt["sha256"])

if __name__ == "__main__":
    main()

