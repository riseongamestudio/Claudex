"""Prune only verified Claudex generated output or a received candidate."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
from typing import Iterable
import re
import shutil
import stat
import subprocess

TMP = Path("/private/tmp")
CACHE = TMP / "claudex-native-latest-312/native-ui/target"
LOCK = TMP / "claudex-native-candidate-build.lock"
LIMIT = 4 * 2**30
PROFILES = tuple(Path(prefix) / mode
                 for prefix in ("", "aarch64-apple-darwin", "x86_64-apple-darwin", "relay")
                 for mode in ("debug", "release"))
TEMP_DIRS = {"examples", "incremental"}
OUTPUT_DIRS = {"build", "deps", ".fingerprint"}
OUTPUT_FILES = {"claudex-native-ui", "libclaudex_native_ui.dylib", "libclaudex_native_ui.rlib",
                "libclaudex_native_ui.d", "claudex-native-ui.d",
                "cockdex-desktop-relay", "cockdex-desktop-relay.d"}


def open_paths() -> list[Path]:
    # NUL framing keeps a newline in a file name from hiding an open output.
    result = subprocess.run(["/usr/sbin/lsof", "-nP", "-F0n"], capture_output=True)
    if result.returncode or result.stderr:
        raise RuntimeError("cannot verify open files")
    names = [os.fsdecode(x[1:]) for x in result.stdout.split(b"\0") if x.startswith(b"n/")]
    if not names:
        raise RuntimeError("empty open-file inventory")
    return [Path(name).resolve() for name in names
            if name.startswith(("/private/tmp/claudex-", "/tmp/claudex-"))]


def opened_under(path: Path, opened: Iterable[Path]) -> bool:
    return any(item == path or path in item.parents for item in opened)


def owned(info: os.stat_result) -> bool:
    return not hasattr(os, "getuid") or info.st_uid == os.getuid()


def usage(path: Path) -> tuple[int, set[Path]]:
    """Like du -sk, count allocated blocks, including all profiles, once per inode."""
    total = 0
    seen = set()
    protected = set()
    device = path.lstat().st_dev
    todo = [path]
    while todo:
        item = todo.pop()
        st = item.lstat()
        if st.st_dev != device:
            raise ValueError("unexpected mount inside compiler cache")
        if not owned(st) or not (stat.S_ISDIR(st.st_mode) or stat.S_ISREG(st.st_mode)):
            protected.add(item)
        if stat.S_ISDIR(st.st_mode):
            todo.extend(item.iterdir())
        elif st.st_nlink > 1:
            inode = (st.st_dev, st.st_ino)
            if inode in seen:
                continue
            seen.add(inode)
        blocks = getattr(st, "st_blocks", None)
        total += blocks * 512 if blocks is not None else st.st_size
    return total, protected


def allocated(path: Path) -> int:
    return usage(path)[0]


def prune_target(root: Path, opened: list[Path], limit: int = LIMIT) -> dict:
    """Bound the entire dedicated target. Never remove a stage, app or general Cargo cache."""
    if (limit < 0 or root.parts[-3:] != CACHE.parts[-3:]
            or root.resolve() != root or root.is_symlink()):
        raise ValueError("not the isolated Claudex target")
    report = dict(status="absent", limit_bytes=limit, bytes_before=0, bytes_after=0, removed=0)
    if not root.exists():
        return report
    if not root.is_dir() or not owned(root.lstat()):
        raise ValueError("unexpected target owner or type")
    size, unsafe = usage(root)
    report.update(status="below_limit", bytes_before=size, bytes_after=size)
    if size <= limit:
        return report
    if any(p == root or (root in p.parents and p.name.startswith(".cargo")
                         and p.name.endswith("lock")) for p in opened):
        report.update(status="deferred", reason="busy_target")
        return report
    protected = set(opened) | unsafe
    profiles = []
    stale = []
    for relative in PROFILES:
        profile = root / relative
        if (profile.resolve() != profile or not profile.is_dir()
                or any(x in unsafe for x in (profile, profile.parent))):
            continue
        marker = profile / ".cargo-lock"
        if marker.is_file() and marker not in unsafe:
            profiles.append(profile)
        # Cargo's hashed outputs used to be the only part of target we measured.
        package = profile / "build/claudex-native-ui"
        if (package.resolve() != package or not package.is_dir()
                or package in unsafe or package.parent in unsafe):
            continue
        generations = sorted((x for x in package.iterdir() if x not in unsafe
                              and re.fullmatch("[0-9a-f]{16}", x.name) and x.is_dir()),
                             key=lambda x: x.stat().st_mtime_ns, reverse=True)
        stale.extend(generations[1:])

    def discard(path: Path) -> None:
        if (root not in path.parents or opened_under(path, protected)
                or path.resolve(strict=True) != path or not owned(path.lstat())):
            return
        if path.is_dir():
            shutil.rmtree(path)
        elif path.is_file():
            path.unlink()
        else:
            return
        report["removed"] += 1

    for old in stale:
        discard(old)
    if stale:
        size = allocated(root)
    # Example binaries and incremental data are cheaper to regenerate than
    # dependencies. Recount after each changed profile for cross-tree hard links.
    cold = sorted((p for p in profiles if not opened_under(p, opened)),
                  key=lambda p: p.stat().st_mtime_ns)
    for directories, files in ((TEMP_DIRS, set()), (OUTPUT_DIRS, OUTPUT_FILES)):
        for profile in cold:
            if size <= limit:
                break
            removed = report["removed"]
            for path in list(profile.iterdir()):
                if ((path.name in directories and path.is_dir())
                        or (path.name in files and path.is_file())):
                    discard(path)
            if report["removed"] != removed:
                size = allocated(root)
    report.update(bytes_after=size, status="pruned" if size <= limit else "deferred")
    if size > limit:
        report["reason"] = "open_or_unmanaged_outputs"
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
    if args.command == "prune":
        if (os.environ.get("CLAUDEX_CACHE_LOCK_HELD") != "1" or LOCK.resolve() != LOCK
                or not LOCK.is_dir() or not owned(LOCK.lstat())):
            raise RuntimeError("candidate compiler lock is required")
        result = prune_target(CACHE, open_paths())
    else:
        result = cleanup_received(args.base, args.token, args.sha256, open_paths(), args.retain_stage)
    print(json.dumps(result))

if __name__ == "__main__":
    main()
