"""Build the production Windows package from the native Slint application.

The old entrypoint silently packaged ``cockdex-preview.exe`` (the retired
WebView application).  Keep this filename as the supported build command, but
delegate it to the native packager so a release cannot regress to WebView.
"""
from pathlib import Path
import runpy

ROOT = Path(__file__).resolve().parent
runpy.run_path(str(ROOT / "package-native-windows.py"), run_name="__main__")
