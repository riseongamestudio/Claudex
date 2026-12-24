"""Open and automatically close an isolated frozen native WebView2 window."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

parser = argparse.ArgumentParser()
parser.add_argument("executable", type=Path)
parser.add_argument("--seconds", type=int, default=8)
parser.add_argument("--report", type=Path, default=Path("build/frozen-gui.json"))
args = parser.parse_args()
exe = args.executable.resolve(strict=True)
report = args.report.resolve()
report.parent.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(prefix="cockdex-gui-env-") as profile:
    env = os.environ.copy()
    for key in ("USERPROFILE", "HOME", "LOCALAPPDATA", "APPDATA", "CODEX_HOME"):
        env[key] = str(Path(profile) / key.lower())
        Path(env[key]).mkdir()
    env["HOMEDRIVE"], env["HOMEPATH"] = os.path.splitdrive(env["USERPROFILE"])
    process = subprocess.Popen([str(exe), "--smoke-gui", str(report), "--seconds", str(args.seconds)],
                               cwd=profile, env=env, creationflags=0x08000000)
    try:
        code = process.wait(timeout=args.seconds + 45)
        result = json.loads(report.read_text(encoding="utf-8"))
        assert code == 0 and result.get("status") == "PASS", result
        assert result.get("frozen") and result.get("loaded") and result.get("closed"), result
        assert result.get("renderer") == "edgechromium", result
        print(json.dumps(result, ensure_ascii=False))
    finally:
        if process.poll() is None:
            process.kill()
            process.wait(timeout=5)
