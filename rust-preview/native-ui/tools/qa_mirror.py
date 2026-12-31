"""Native Android QA only on the locally assigned device. Never fall back to another phone."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import socket
import re
import subprocess
import sys
import time

BASE = Path(__file__).resolve().parents[1]
BUILD = BASE.parent / "android/native-gradle/.generated"
ADB = Path(os.environ["LOCALAPPDATA"]) / "Android/Sdk/platform-tools/adb.exe"
HOST = "127.0.0.1"
TARGET = Path(os.environ["LOCALAPPDATA"]) / "Claudex" / "qa-device.json"


def assigned_device():
    if not TARGET.is_file():
        raise RuntimeError("Configure the assigned Claudex QA phone before accessing a device")
    profile = json.loads(TARGET.read_text(encoding="utf-8-sig"))
    port, serial, model = profile["port"], profile["serial"], profile["model"]
    transport = profile.get("transport", serial)
    if type(port) is not int or port not in (5100, 5037, 5038):
        raise RuntimeError("Unsupported ADB server")
    # A forwarded server can also enumerate unrelated devices. Its transport
    # must be an exact USB serial, with an explicit mirror assignment.
    if port == 5038 and (profile.get("route") != "mac-usb" or transport != serial):
        raise RuntimeError("Expected an explicitly assigned Mac USB serial")
    if not all(isinstance(x, str) and x.strip() and not x.startswith("-") for x in [serial, model, transport]):
        raise RuntimeError("Invalid QA device identity")
    return port, serial, model, transport

sys.path.insert(0, str(BASE.parent / "android"))
from package_native_fcm import APPLICATION_ID, PREVIEW_ID, verify_apk_features, verify_native_libraries


def adb(target, *args, timeout=12):
    port, _, _, transport = target
    return subprocess.check_output(
        [str(ADB), "-H", HOST, "-P", str(port), "-s", transport, *args],
        timeout=timeout, stderr=subprocess.STDOUT,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    ).decode("utf-8", errors="replace").strip()


def verify_device(target):
    port, serial, model, transport = target
    with socket.create_connection((HOST, port), timeout=2):
        pass
    if adb(target, "get-state") != "device" or adb(target, "get-serialno") != transport:
        raise RuntimeError("Assigned transport is unavailable")
    # Wi-Fi transports use IP:port, which can be reused by another device.
    if (adb(target, "shell", "getprop", "ro.serialno") != serial
            or adb(target, "shell", "getprop", "ro.product.model") != model):
        raise RuntimeError("Unexpected hardware identity on the assigned transport")


def parse_args(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--install", action="store_true", help="Install only on the assigned QA device")
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--fcm", dest="fcm", action="store_true", help="Use the full native FCM package (default)")
    choice.add_argument("--offline-only", dest="fcm", action="store_false", help="Explicitly allow the native preview APK without Firebase push")
    parser.set_defaults(fcm=True)
    parser.add_argument("--verify-artifact-only", action="store_true", help="Check local APK and Cargo provenance without accessing a device")
    cfg = parser.parse_args(argv)
    if cfg.verify_artifact_only and cfg.install:
        parser.error("--verify-artifact-only cannot install")
    return cfg


def verify_artifact(fcm=True):
    build = BUILD / ("artifacts" if fcm else "preview-artifacts")
    package = APPLICATION_ID if fcm else PREVIEW_ID
    meta = json.loads((build / "receipt.json").read_text(encoding="utf8"))
    apk = build / (f"Claudex-native-fcm-{int(meta['version_code'])}-debug.apk" if fcm else "Claudex-preview.apk")
    sha = hashlib.sha256(apk.read_bytes()).hexdigest()
    verified = (meta["status"] == "PASS" and meta["signing_mode"] == "existing_debug"
                and meta["package"] == package and meta["cargo_freshness_verified"]
                and not meta["webview_bytecode_present"]
                and meta.get("side_by_side", False) == (not fcm)
                and meta["fcm_manifest_verified"] == fcm and meta["fcm_bytecode_verified"] == fcm)
    expected = "1013c9bc258bb9e660f2059241f0411904c491054d4d9d886a9582900ea4761f"
    if sha != meta["sha256"] or meta["signing_certificate_sha256"] != expected or not verified:
        raise RuntimeError("Expected a verified native debug build")
    bt = ADB.parents[1] / "build-tools/36.1.0"
    aapt = bt / "aapt2.exe"
    jdk = Path(os.environ.get("JAVA_HOME") or Path(os.environ["ProgramFiles"]) / "Android/Android Studio/jbr")
    signatures = subprocess.check_output([str(jdk / "bin/java.exe"), "-jar", str(bt / "lib/apksigner.jar"),
        "verify", "--print-certs", str(apk)], timeout=60,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).decode("utf8", errors="replace")
    if re.findall(r"Signer #\d+ certificate SHA-256 digest: ([a-f0-9]+)", signatures) != [expected]:
        raise RuntimeError("APK is not signed by the assigned QA certificate")
    badging = subprocess.check_output([str(aapt), "dump", "badging", str(apk)],
        timeout=15, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    if not badging.startswith(("package: name='" + package + "' ").encode()):
        raise RuntimeError("Unexpected Android application ID")
    if f"versionCode='{int(meta['version_code'])}'".encode() not in badging.splitlines()[0]:
        raise RuntimeError("APK version differs from packaging receipt")
    manifest = subprocess.check_output([str(aapt), "dump", "xmltree", str(apk), "--file", "AndroidManifest.xml"],
        timeout=15, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).decode("utf8")
    libraries, _ = verify_native_libraries(ADB.parents[1])
    verify_apk_features(apk, manifest, libraries, require_fcm=fcm)
    return apk, sha


def main():
    cfg = parse_args()
    if cfg.verify_artifact_only:
        apk, sha = verify_artifact(cfg.fcm)
        print(json.dumps(dict(status="ARTIFACT_VERIFIED", artifact=str(apk), sha256=sha,
                              full_fcm=cfg.fcm, device_accessed=False), indent=2))
        return
    target = assigned_device()
    port, serial, model, _ = target
    if not cfg.install:
        verify_device(target)
        print(serial, model, "verified")
        return
    # Check the complete local payload before contacting the assigned phone.
    apk, sha = verify_artifact(cfg.fcm)
    out = BASE / "target" / "mirror-install" / (time.strftime("%Y%m%d-%H%M%S") + "-" + sha[:10])
    out.mkdir(parents=True, exist_ok=False)
    package = APPLICATION_ID if cfg.fcm else PREVIEW_ID
    check = dict(serial=serial, model=model, port=port, package=package, sha256=sha,
                 full_fcm=cfg.fcm, cargo_freshness_verified=True,
                 production_features_verified=cfg.fcm, status="FAIL")
    try:
        verify_device(target)
        response = adb(target, "install", "--no-streaming", "-r", str(apk), timeout=100)
        if "Success" not in response.splitlines():
            raise RuntimeError("Android did not confirm installation")
        verify_device(target)
        path = adb(target, "shell", "pm", "path", package).splitlines()[0].removeprefix("package:")
        if not path.startswith("/data/app/") or not path.endswith("/base.apk") or package not in path:
            raise RuntimeError("Package Manager returned an unexpected path")
        check["installed_sha256"] = adb(target, "shell", "sha256sum", path, timeout=25).split()[0]
        if sha != check["installed_sha256"]:
            raise RuntimeError("Installed package differs from local candidate")
        check["status"] = "INSTALL_VERIFIED"
    except subprocess.CalledProcessError as exc:
        check["error"] = exc.output.decode(errors="replace")[-600:]
        raise
    except Exception as exc:
        check["error"] = str(exc)
        raise
    finally:
        (out / "receipt.json").write_text(json.dumps(check, indent=2), encoding="utf8")
        print(out, check["status"])


if __name__ == "__main__":
    main()
