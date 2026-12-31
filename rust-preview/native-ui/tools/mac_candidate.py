"""Prepare immutable native macOS source snapshots; build only with --execute.

No install, launch, LaunchAgent, notification, or live app operation is performed.
The Mac runner preserves a local PeerLink patch, or reuses the pinned git cache.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import time
import tomllib
import uuid

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = tomllib.loads((ROOT / "native-ui/Cargo.toml").read_text(encoding="utf-8"))
PIN = MANIFEST["dependencies"]["peerlink"]["rev"]
if not re.fullmatch(r"[0-9a-f]{40}", PIN):
    raise ValueError("Native PeerLink dependency must be pinned to a full commit")
SKIP = {"target", ".git", "__pycache__", "node_modules"}


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def write_json(path: Path, value: dict) -> None:
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def peerlink_source() -> dict:
    dependency = MANIFEST["dependencies"]["peerlink"]
    git = dependency["git"]
    packages = [p for p in tomllib.loads((ROOT / "native-ui/Cargo.lock").read_text(
        encoding="utf-8"))["package"] if p["name"] == "peerlink"]
    if len(packages) != 1:
        raise ValueError("exactly one locked PeerLink package is required")
    patch = MANIFEST.get("patch", {}).get(git, {}).get("peerlink")
    if patch is None:
        if PIN not in packages[0].get("source", ""):
            raise ValueError("unpatched PeerLink lock must retain its pinned git revision")
        return {"mode": "pinned_git_cache", "git": git, "base_rev": PIN,
                "package_version": packages[0]["version"],
                "path": "/tmp/claudex-peerlink-a34b63d"}
    if not isinstance(patch, dict) or set(patch) != {"path"} or patch["path"] != "vendor/peerlink":
        raise ValueError("only the reviewed vendor/peerlink path patch is supported")
    directory = ROOT / "native-ui/vendor/peerlink"
    package = tomllib.loads((directory / "Cargo.toml").read_text(encoding="utf-8"))["package"]
    if package["name"] != "peerlink" or package["version"] != packages[0]["version"]:
        raise ValueError("vendored PeerLink package and lock disagree")
    if "source" in packages[0]:
        raise ValueError("vendored PeerLink lock must have no git/registry source")
    for name in ("LICENSE", "src/lib.rs", "src/stream.rs"):
        if not (directory / name).is_file():
            raise ValueError(f"missing vendored PeerLink input: {name}")
    return {"mode": "vendored_patch", "git": git, "base_rev": PIN,
            "package_version": package["version"],
            "path": "native-ui/vendor/peerlink"}


def paths() -> list[Path]:
    result: set[Path] = set()

    def add(path: Path) -> None:
        if path.is_symlink():
            raise RuntimeError(f"snapshot source symlink requires review: {path}")
        path = path.resolve(strict=True)
        path.relative_to(ROOT)
        if path.is_file():
            result.add(path)
        else:
            for current, dirs, names in os.walk(path):
                dirs[:] = sorted(d for d in dirs if d not in SKIP)
                for name in dirs:
                    if (Path(current) / name).is_symlink():
                        raise RuntimeError(f"snapshot directory symlink requires review: {Path(current) / name}")
                for name in sorted(names):
                    item = Path(current) / name
                    if item.is_symlink():
                        raise RuntimeError(f"snapshot source symlink requires review: {item}")
                    if item.suffix not in {".pyc", ".pyo"}:
                        result.add(item)

    # Whatever the crate keeps in Git: the code reads files from any of it.
    tracked = subprocess.run(["git", "ls-files", "-z", "native-ui"], cwd=ROOT, check=True,
                             capture_output=True, text=True, encoding="utf-8").stdout
    for name in sorted({"/".join(n.split("/")[:2]) for n in tracked.split("\0") if n}):
        add(ROOT / name)
    for name in ["assets", "relay-host", "package-native-macos.sh",
                 "src/mobile_notices.rs", "src/watchdog.rs"]:
        add(ROOT / name)
    # Include every declared local dependency, including target-specific paths.
    seen: set[Path] = set()
    def dependencies(manifest: Path) -> None:
        if manifest in seen:
            return
        seen.add(manifest)
        def visit(value):
            if not isinstance(value, dict):
                return
            for key, child in value.items():
                if key in {"dependencies", "dev-dependencies", "build-dependencies"}:
                    for dependency in child.values():
                        if isinstance(dependency, dict) and "path" in dependency:
                            directory = (manifest.parent / dependency["path"]).resolve(strict=True)
                            add(directory)
                            dependencies(directory / "Cargo.toml")
                else:
                    visit(child)
        parsed = tomllib.loads(manifest.read_text(encoding="utf-8"))
        visit(parsed)
        # Cargo patch tables are package maps, not dependency tables. Include
        # their complete local trees, licenses and recursively nested sources.
        for packages in parsed.get("patch", {}).values():
            for patch in packages.values():
                if isinstance(patch, dict) and "path" in patch:
                    directory = manifest.parent / patch["path"]
                    add(directory)
                    dependencies(directory.resolve(strict=True) / "Cargo.toml")
    dependencies(ROOT / "native-ui/Cargo.toml")
    return sorted(result)


def prepare(output: Path, candidate: str) -> None:
    if not re.fullmatch(r"[A-Za-z0-9_-]+", candidate):
        raise ValueError("candidate must contain letters, digits, underscore or hyphen")
    output.mkdir(parents=True, exist_ok=True)
    archive_path = output / "source.tgz"
    if archive_path.exists() or (output / "source-manifest.json").exists():
        raise FileExistsError("choose a new output directory; snapshots are never overwritten")
    source = peerlink_source()
    collected = {p.relative_to(ROOT).as_posix(): p.read_bytes() for p in paths()}
    # What the package carries from the top of the project.
    top = {name: ROOT.parent / name for name in ("LICENSE", "README.md")}
    runtime = ROOT.parent / "integrations"
    for item in (ROOT / "native-ui/tools/bridge-files.txt").read_text(encoding="utf-8").splitlines():
        path = runtime / item
        if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(runtime.resolve()):
            raise ValueError(f"Invalid plugin runtime path: {item}")
        top["integrations/" + item] = path
    assert not top.keys() & collected.keys()
    collected.update((name, path.read_bytes()) for name, path in top.items())
    required = {"native-ui/spikes/stats-blur/Cargo.toml",
                "native-ui/spikes/stats-blur/src/lib.rs", "native-ui/src/lib.rs",
                "native-ui/tools/mac_candidate.sh", "native-ui/tools/mac_cache.py"}
    assert required <= collected.keys(), required - collected.keys()
    assert PIN in collected["native-ui/Cargo.toml"].decode("utf-8")
    if PIN.encode() not in collected["native-ui/tools/mac_candidate.sh"]:
        raise ValueError("Mac staging runner and native PeerLink revision disagree")
    if source["mode"] == "vendored_patch":
        vendor_files = [{"path": name, "bytes": len(data), "sha256": digest(data)}
                        for name, data in sorted(collected.items())
                        if name.startswith(source["path"] + "/")]
        assert vendor_files and any(f["path"].endswith("/src/stream.rs") for f in vendor_files)
        source.update(files=vendor_files, tree_sha256=digest(
            json.dumps(vendor_files, sort_keys=True, separators=(",", ":")).encode()))
    manifest = {
        "candidate": candidate, "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "git_head": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "dirty_source": True, "peerlink_rev": PIN, "peerlink_source": source,
        "scope": "isolated package and offscreen render; no live app operations",
        "files": [{"path": name, "bytes": len(data), "sha256": digest(data)}
                  for name, data in sorted(collected.items())],
    }
    manifest_data = (json.dumps(manifest, indent=2) + "\n").encode()
    with tarfile.open(archive_path, "w:gz") as archive:
        for name, data in sorted({**collected, "source-manifest.json": manifest_data}.items()):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = 0o644
            archive.addfile(info, io.BytesIO(data))
    # Catch concurrent writers before advertising the snapshot as ready.
    for name, data in collected.items():
        source = top.get(name, ROOT / name)
        assert source.read_bytes() == data, f"source changed during snapshot: {name}"
    assert {p.relative_to(ROOT).as_posix() for p in paths()} == set(collected) - top.keys(), "snapshot source file set changed"
    assert peerlink_source() == {k: v for k, v in manifest["peerlink_source"].items()
                                if k not in {"files", "tree_sha256"}}, "PeerLink mode changed during snapshot"
    (output / "source-manifest.json").write_bytes(manifest_data)
    receipt = {"status": "PREPARED_NOT_BUILT", "candidate": candidate,
               "files": len(collected), "archive_sha256": digest(archive_path.read_bytes()),
               "manifest_sha256": digest(manifest_data), "ssh_alias": "riseon-mac",
               "peerlink_cache": ("/tmp/claudex-peerlink-a34b63d"
                                  if manifest["peerlink_source"]["mode"] == "pinned_git_cache" else None),
               "peerlink_rev": PIN, "peerlink_source": manifest["peerlink_source"],
               "compiler_cache": "/tmp/claudex-native-latest-312/native-ui/target",
               "remote_build_started": False}
    write_json(output / "preparation-receipt.json", receipt)
    print(json.dumps(receipt, indent=2))


def cache_reports(log: bytes) -> dict:
    """Keep both measurements even for a failed build with no result archive."""
    reports = {}
    for line in log.splitlines():
        for phase in ("before", "final"):
            prefix = f"CLAUDEX_MAC_CACHE_{phase.upper()}=".encode()
            if not line.startswith(prefix):
                continue
            try:
                data = json.loads(line[len(prefix):])
                if not isinstance(data, dict) or data.get("status") not in (
                        "error", "deferred", "pruned", "below_limit", "absent"):
                    raise ValueError("invalid cache receipt")
                reports[phase] = data
            except (ValueError, UnicodeError):
                reports[phase] = {"status": "error", "reason": "invalid_cache_receipt"}
    return reports


def execute(output: Path, confirmed: bool, retain_stage: bool = False) -> None:
    if not confirmed:
        raise ValueError("--execute requires --snapshot-approved after snapshot review")
    receipt = json.loads((output / "preparation-receipt.json").read_text())
    archive = output / "source.tgz"
    assert digest(archive.read_bytes()) == receipt["archive_sha256"]
    journal = output / "dispatch-receipt.json"
    if journal.exists():
        raise FileExistsError("dispatch already recorded; inspect it before any retry")
    token = receipt["candidate"] + "-" + uuid.uuid4().hex[:12]
    remote = f"/tmp/claudex-native-{token}-source.tgz"
    flags = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
    options = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=15"]
    state = {"status": "UPLOADING_SOURCE", "remote_archive": remote,
             "token": token, "ssh_alias": "riseon-mac"}
    write_json(journal, state)
    base = f"/tmp/claudex-native-{token}"
    with tarfile.open(archive, "r:gz") as frozen:
        runner_file = frozen.extractfile("native-ui/tools/mac_candidate.sh")
        assert runner_file is not None
        runner = runner_file.read()

    def remote_run(command: list[str], script: bytes) -> "subprocess.CompletedProcess[bytes]":
        """One short call, repeated while only the connection fails (255/120)."""
        for attempt in range(40):
            try:
                done = subprocess.run(command, input=script, capture_output=True,
                                      timeout=180, creationflags=flags)
                if done.returncode not in (120, 255):
                    return done
            except subprocess.TimeoutExpired:
                pass
            time.sleep(min(15, 3 + attempt))
        raise ConnectionError(f"riseon-mac unreachable; the build may still run, see {base}.exit there")

    def fetch(name: str, target: Path) -> None:
        done = remote_run(["scp", *options, f"riseon-mac:{name}", str(target)], b"")
        if done.returncode != 0:
            raise RuntimeError(done.stderr.decode(errors="replace"))

    sent = remote_run(["scp", *options, str(archive), f"riseon-mac:{remote}"], b"")
    if sent.returncode != 0:
        raise RuntimeError(sent.stderr.decode(errors="replace"))
    # The Mac owns the build: a dropped connection neither stops it nor loses its
    # exit code, and asking twice to start it starts it once.
    shell = ["ssh", *options, "riseon-mac", "sh", "-s", "--", base, remote,
             receipt["archive_sha256"], token]
    start = (b"set -eu\ncat > \"$1.sh.$$\" <<'CLAUDEX_RUNNER_END'\n" + runner.rstrip(b"\n")
             + b"\nCLAUDEX_RUNNER_END\nmv \"$1.sh.$$\" \"$1.sh\"\nmkdir \"$1.started\" 2>/dev/null || exit 0\n"
             b"nohup sh -c 'code=0; sh \"$1.sh\" \"$2\" \"$3\" \"$4\" >\"$1.out\" 2>\"$1.err\" || code=$?; "
             b"echo $code >\"$1.exit.part\"; mv \"$1.exit.part\" \"$1.exit\"' build \"$@\" "
             b"</dev/null >/dev/null 2>&1 &\necho $! >\"$1.pid\"\n")
    state["status"] = "BUILD_DISPATCHED_RECEIPT_PENDING"
    write_json(journal, state)
    started = remote_run(shell, start)
    if started.returncode != 0:
        raise RuntimeError(started.stderr.decode(errors="replace"))
    # Only a live process counts as running: with its files cleared away there is
    # nothing left to wait for, and waiting would never end.
    ask = (b'[ -f "$1.exit" ] || [ -f "$1.pid" ] || sleep 3\n'
           b'if [ -f "$1.exit" ]; then cat "$1.exit"; elif kill -0 "$(cat "$1.pid" 2>/dev/null)" 2>/dev/null; '
           b'then echo running; else sleep 1; cat "$1.exit" 2>/dev/null || echo gone; fi\n')
    while True:
        answer = remote_run(shell, ask).stdout.decode().strip()
        if answer != "running":
            break
        time.sleep(10)
    code = int(answer) if answer.isdigit() else 1
    state.update(status="TERMINAL" if answer.isdigit() else "BUILD_VANISHED", exit_code=code)
    write_json(journal, state)
    fetch(f"{base}.out", output / "mac-build.stdout.log")
    fetch(f"{base}.err", output / "mac-build.stderr.log")
    state["compiler_cache"] = cache_reports((output / "mac-build.stdout.log").read_bytes())
    write_json(journal, state)
    if code == 0:
        fetch(f"{base}-result.tgz", output / "mac-result.tgz")
        state["result_archive_sha256"] = digest((output / "mac-result.tgz").read_bytes())
        remote_digest = remote_run(shell, b'shasum -a 256 "$1-result.tgz"\n').stdout.decode().split()[0]
        if not re.fullmatch(r"[0-9a-f]{64}", remote_digest) or remote_digest != state["result_archive_sha256"]:
            raise RuntimeError("Mac result hash differs; remote files were retained")
        state["remote_result_verified"] = True
        write_json(journal, state)
        cleaner = Path(__file__).with_name("mac_cache.py").read_bytes()
        retained = " --retain-stage" if retain_stage else ""
        cleanup = (f'python3 - received --base "$1" --token "$4" --sha256 {remote_digest}{retained} <<\'CLAUDEX_CLEANUP_END\'\n'.encode()
                   + cleaner + b"\nCLAUDEX_CLEANUP_END\n")
        # Receipt delivery is complete. A transient cleanup connection must not
        # redispatch a build or turn a verified artifact into a failed build.
        try:
            cleaned = subprocess.run(shell, input=cleanup, capture_output=True, timeout=25, creationflags=flags)
            state["remote_cleanup"] = (json.loads(cleaned.stdout) if cleaned.returncode == 0
                                       else {"status": "pending", "reason": "cleanup_unconfirmed"})
        except (subprocess.TimeoutExpired, OSError, ValueError):
            state["remote_cleanup"] = {"status": "pending", "reason": "cleanup_unconfirmed"}
        write_json(journal, state)
    print(json.dumps(state, indent=2))
    raise SystemExit(code)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--candidate", default="325")
    parser.add_argument("--execute", action="store_true")
    parser.add_argument("--snapshot-approved", action="store_true")
    parser.add_argument("--retain-remote-stage", action="store_true",
                        help="Keep a successful received stage for additional isolated diagnostics")
    args = parser.parse_args()
    if args.execute:
        execute(args.output.resolve(), args.snapshot_approved, args.retain_remote_stage)
    else:
        prepare(args.output.resolve(), args.candidate)


if __name__ == "__main__":
    main()
