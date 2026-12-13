# Build on Windows x64 with Python 3.11. Only explicit application assets ship.
from pathlib import Path
import runpy
from PyInstaller.utils.hooks import collect_all
from PyInstaller.utils.win32.versioninfo import (
    FixedFileInfo, StringFileInfo, StringStruct, StringTable, VarFileInfo, VarStruct, VSVersionInfo,
)

root = Path(SPECPATH)
app = root / "app"
generated = root / "build" / "generated"
generated.mkdir(parents=True, exist_ok=True)
# runpy source is also compiled as a module so Analysis follows every launcher import.
launcher_source = (app / "launcher.pyw").read_bytes()
launcher_module = generated / "desktop_launcher.py"
if not launcher_module.is_file() or launcher_module.read_bytes() != launcher_source:
    launcher_module.write_bytes(launcher_source)
assets = ["launcher.pyw", "index.html", "form-fields.js", "control.js", "control.css", "chat-controls.js", "chat-controls.css", "command-palette.js", "command-palette.css", "chat-search.js", "chat-search.css", "chat-shell.js",
          "chat-shell.css", "view-options.js", "view-options.css", "accounts.js", "accounts.css", "chat-filters.js", "chat-filters.css", "monitor.svg", "monitor.ico", "monitor.png", "toast.ps1"]
missing = [name for name in assets if not (app / name).is_file()]
if missing:
    raise SystemExit("Missing application assets: " + ", ".join(missing))
datas = [(str(app / name), ".") for name in assets]
datas += [(str(app / 'relay-protocol-contract.json'), '.'),
          (str(app / 'native-thread-controls-protocol-contract.json'), '.')]
android_stage = runpy.run_path(str(root / 'scripts/stage-android-update.py'))
android_folder, android_report = android_stage['stage_android_update'](root)
datas += [(str(android_folder / name), 'android') for name in ('Cockdex-android.apk', 'android-update.json')]
if (app / "pets").is_dir():
    datas += [(str(app / "pets"), "pets")]
binaries = []
hiddenimports = ["server", "preview", "quota_usage", "control", "notifications", "discovery", "network", "updates",
                 "pet", "pet_actions", "pet_motion", "pet_notifications", "desktop",
                 "external_control", "external_cli", "external_desktop", "desktop_relay", "bridge_provenance"]
for package in ("webview", "pythonnet", "clr_loader", "zeroconf", "ifaddr", "PIL"):
    package_datas, package_binaries, package_hidden = collect_all(package)
    datas += package_datas
    binaries += package_binaries
    hiddenimports += package_hidden
datas += [(str(root / "build" / "third-party"), "licenses")]
a = Analysis([str(app / "main.py")], pathex=[str(app), str(generated)], binaries=binaries,
             datas=datas, hiddenimports=hiddenimports,
             # PyInstaller also excludes __main__ when analyzing the graph.
             # Declare it here so the saved Analysis cache can be reused.
             excludes=["tkinter", "PyQt5", "PyQt6", "PySide2", "PySide6", "gi", "wx", "__main__"],
             module_collection_mode={"zeroconf": "py", "ifaddr": "py"},
             noarchive=False)
pyz = PYZ(a.pure)
version_resource = VSVersionInfo(
    ffi=FixedFileInfo(filevers=(0, 1, 34, 0), prodvers=(0, 1, 34, 0), OS=0x40004, fileType=1),
    kids=[
        StringFileInfo([StringTable("040904B0", [
            StringStruct("FileDescription", "Cockdex"),
            StringStruct("ProductName", "Cockdex"),
            StringStruct("FileVersion", "0.1.34"),
            StringStruct("ProductVersion", "0.1.34"),
        ])]),
        VarFileInfo([VarStruct("Translation", [0x409, 1200])]),
    ],
)
exe = EXE(pyz, a.scripts, [], exclude_binaries=True, name="Cockdex",
          debug=False, bootloader_ignore_signals=False, strip=False, upx=False,
          console=False, disable_windowed_traceback=False,
          version=version_resource,
          icon=str(app / "monitor.ico"))
coll = COLLECT(exe, a.binaries, a.datas, strip=False, upx=False, name="Cockdex")
