"""Prune only verified Claudex generated output or a received candidate."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess

CACHE = Path("/private/tmp/claudex-native-latest-312/native-ui/target/debug/build/claudex-native-ui")
TMP = Path("/private/tmp")

def open_paths() -> list[Path]:
    result = subprocess.run(["lsof", "-n", "-F", "n"], capture_output=True, text=True)
    if result.returncode not in (0, 1):
        raise RuntimeError("cannot verify open files")
    return [Path(line[1:]).resolve() for line in result.stdout.splitlines() if line.startswith("n/")]

def opened_under(path: Path, opened: list[Path]) -> bool:
    return any(item == path or path in item.parents for item in opened)

def allocated(path: Path) -> int:
    total = 0
    for current, directories, files in os.walk(path, followlinks=False):
        for name in directories + files:
            item = Path(current) / name
            info = item.lstat()
            blocks = getattr(info, "st_blocks", None)
            total += blocks * 512 if blocks is not None else info.st_size
    return total

def prune_generated(root: Path, opened: list[Path], keep: int = 8, limit: int = 4 * 2**30) -> dict:
    if keep < 1 or limit < 0:
        raise ValueError("invalid retention")
    if not root.exists():
        return {"status": "absent", "removed": 0}
    if (root.is_symlink() or root.resolve() != root or root.name != "claudex-native-ui"
            or [p.name for p in list(root.parents)[:3]] != ["build", "debug", "target"]):
        raise ValueError("not the Claudex generated debug root")
    rows = sorted((p for p in root.iterdir() if p.is_dir() and not p.is_symlink()
                   and re.fullmatch("[0-9a-f]{16}", p.name)),
                  key=lambda p: p.stat().st_mtime, reverse=True)
    size = sum(allocated(p) for p in rows)
    report = {"status": "below_limit", "bytes_before": size, "removed": 0, "kept_newest": keep}
    if size <= limit:
        return report
    for path in rows[keep:]:
        if path.resolve() != path or path.parent != root or opened_under(path, opened):
            continue
        shutil.rmtree(path)
        report["removed"] += 1
    report["status"] = "pruned"
    return report

def cleanup_received(base: Path, token: str, expected: str, opened: list[Path],
                     retain: bool = False, tmp: Path = TMP) -> dict:
    tmp = tmp.resolve()
    if not re.fullmatch("[A-Za-z0-9_-]+-[0-9a-f]{12}", token):
        raise ValueError("invalid candidate token")
    if not re.fullmatch("[0-9a-f]{64}", expected):
        raise ValueError("invalid result hash")
    prefix = "claudex-native-" + token
    # The caller normally uses /tmp; resolve that one system alias once.
    if base.parent.resolve() != tmp or base.name != prefix or base.is_symlink():
        raise ValueError("candidate escaped the temporary root")
    base = tmp / prefix
    result = tmp / (prefix + "-result.tgz")
    if result.is_symlink() or not result.is_file():
        raise ValueError("received result is missing")
    if hashlib.sha256(result.read_bytes()).hexdigest() != expected:
        raise ValueError("received result differs")
    stages = [p for p in tmp.glob(prefix + ".*") if p.is_dir() and not p.is_symlink()
              and re.fullmatch(re.escape(prefix) + r"\.[A-Za-z0-9]{8}", p.name)]
    for stage in stages:
        if stage.resolve() != stage or not (stage / "source-manifest.json").is_file():
            raise ValueError("candidate stage is not owned")
        receipt = json.loads((stage / "receipt.json").read_text())
        if receipt.get("status") != "PASS":
            raise ValueError("candidate did not pass")
    if retain or any(opened_under(p, opened) for p in stages):
        return {"status": "retained", "reason": "requested" if retain else "open_files", "removed_stages": 0}
    for stage in stages:
        shutil.rmtree(stage)
    removed = 0
    for suffix in ("-source.tgz", "-result.tgz", "-stage.txt", ".sh", ".out", ".err", ".exit", ".pid"):
        path = tmp / (prefix + suffix)
        if path.is_file() and not path.is_symlink() and not opened_under(path, opened):
            path.unlink()
            removed += 1
    started = tmp / (prefix + ".started")
    if started.is_dir() and not started.is_symlink():
        try:
            started.rmdir()
        except OSError:
            pass
    return {"status": "cleaned", "removed_stages": len(stages), "removed_files": removed}

def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("prune")
    received = sub.add_parser("received")
    received.add_argument("--base", required=True, type=Path)
    received.add_argument("--token", required=True)
    received.add_argument("--sha256", required=True)
    received.add_argument("--retain-stage", action="store_true")
    args = parser.parse_args()
    opened = open_paths()
    if args.command == "prune":
        if os.environ.get("CLAUDEX_CACHE_LOCK_HELD") != "1":
            raise RuntimeError("candidate compiler lock is required")
        result = prune_generated(CACHE, opened)
    else:
        result = cleanup_received(args.base, args.token, args.sha256, opened, args.retain_stage)
    print(json.dumps(result))

if __name__ == "__main__":
    main()
