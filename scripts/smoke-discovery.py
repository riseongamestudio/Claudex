"""Exercise the frozen mDNS implementation briefly, without launching a backend."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

parser = argparse.ArgumentParser()
parser.add_argument("executable", type=Path)
parser.add_argument("--report", type=Path, default=Path("build/frozen-discovery.json"))
args = parser.parse_args()
exe = args.executable.resolve(strict=True)
report = args.report.resolve()
report.parent.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(prefix="cockdex-mdns-env-") as folder:
    env = os.environ.copy()
    for key in ("USERPROFILE", "HOME", "LOCALAPPDATA", "APPDATA", "CODEX_HOME"):
        env[key] = str(Path(folder) / key.lower())
        Path(env[key]).mkdir()
    env["HOMEDRIVE"], env["HOMEPATH"] = os.path.splitdrive(env["USERPROFILE"])
    process = subprocess.Popen([str(exe), "--smoke-discovery", str(report)],
                               cwd=folder, env=env, creationflags=0x08000000)
    try:
        code = process.wait(timeout=25)
        result = json.loads(report.read_text(encoding="utf-8"))
        assert code == 0 and result.get("status") in ("PASS", "SKIP"), result
        assert result.get("frozen"), result
        print(json.dumps(result, ensure_ascii=False))
    finally:
        if process.poll() is None:
            process.kill()
            process.wait(timeout=5)
