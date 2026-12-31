"""Scoped filesystem fixtures: no Mac, compiler cache or live stage access."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
spec = importlib.util.spec_from_file_location("mac_cache", Path(__file__).with_name("mac_cache.py"))
cache = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cache)

class CacheTests(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory(prefix="claudex-cache-fixture-")
        self.root = Path(self.work.name).resolve()
    def tearDown(self):
        self.work.cleanup()
    def generated(self):
        root=self.root/"claudex-native-latest-312/native-ui/target/debug/build/claudex-native-ui"
        root.mkdir(parents=True)
        rows=[]
        for i in range(5):
            p=root/f"{i:016x}";p.mkdir();(p/"out").write_bytes(b"fixture"*1000)
            os.utime(p,(i+1,i+1));rows.append(p)
        return root, rows
    def profile(self, name):
        root = self.root / "claudex-native-latest-312/native-ui/target"
        p = root / name
        (p / "build").mkdir(parents=True, exist_ok=True)
        (p / ".cargo-lock").touch()
        return root, p

    def test_sum_includes_release_cross_target_relay_and_examples(self):
        files = []
        for name in ("debug", "release", "aarch64-apple-darwin/release",
                     "x86_64-apple-darwin/release", "relay/release"):
            root, p = self.profile(name)
            q = p / ("examples" if name == "debug" else "build") / "lib"
            q.parent.mkdir(exist_ok=True)
            q.write_bytes(b"x" * 32768)
            files.append(q)
        before = cache.allocated(root)
        self.assertGreaterEqual(before, 5 * 32768)
        limit = before // 3
        result = cache.prune_target(root, [], limit=limit)
        self.assertEqual(result["status"], "pruned")
        self.assertEqual(result["bytes_before"], before)
        self.assertEqual(result["bytes_after"], cache.allocated(root))
        self.assertLessEqual(result["bytes_after"], limit)
        self.assertEqual(result["limit_bytes"], limit)
        self.assertTrue(any(not f.exists() for f in files[1:]))
        self.assertEqual(cache.prune_target(root, [], limit=limit)["removed"], 0)

    def test_no_debug_profile_and_open_cross_target(self):
        root, cross = self.profile("aarch64-apple-darwin/release")
        _, host = self.profile("release")
        opened = cross / "build/lib"
        opened.write_bytes(b"o" * 32768)
        (host / "build/lib").write_bytes(b"h" * 32768)
        report = cache.prune_target(root, [opened], limit=1)
        self.assertEqual(report["status"], "deferred")
        self.assertGreater(report["bytes_after"], report["limit_bytes"])
        self.assertTrue(opened.exists())
        self.assertFalse((host / "build/lib").exists())

    def test_open_cargo_lock_prevents_any_pruning(self):
        root, p = self.profile("debug")
        payload = p / "build/payload"
        payload.write_bytes(b"x" * 32768)
        report = cache.prune_target(root, [p / ".cargo-build-lock"], limit=0)
        self.assertEqual(report["status"], "deferred")
        self.assertEqual(report["removed"], 0)
        self.assertTrue(payload.exists())

    def test_unknown_content_counted_but_never_deleted(self):
        root, p = self.profile("debug")
        other = root / "my-release-notes.txt"
        other.write_bytes(b"z" * 32768)
        out = p / "build/compiler-cache"
        out.write_bytes(b"x" * 8192)
        marker = p / "manual.zip"
        marker.write_bytes(b"kept")
        report = cache.prune_target(root, [], limit=1)
        self.assertEqual(report["status"], "deferred")
        self.assertFalse(out.exists())
        self.assertEqual(marker.read_bytes(), b"kept")
        self.assertEqual(other.stat().st_size, 32768)
        self.assertEqual(report["bytes_after"], cache.allocated(root))

    def test_hard_linked_outputs_do_not_double_charge_space(self):
        root, p = self.profile("debug")
        first = p / "build/data"
        first.write_bytes(b"x" * 32768)
        before = cache.allocated(root)
        os.link(first, p / "build/linked")
        self.assertEqual(before, cache.allocated(root))
        self.assertEqual(cache.prune_target(root, [], limit=before)["removed"], 0)

    def test_symlinked_profile_never_traversed(self):
        root, p = self.profile("debug")
        outside = self.root / "other-work" / "release"
        (outside / "build").mkdir(parents=True)
        (outside / ".cargo-lock").touch()
        keep = outside / "build/keep"
        keep.write_bytes(b"x" * 32768)
        try:
            (root / "release").symlink_to(outside, target_is_directory=True)
        except OSError as error:
            self.skipTest(str(error))
        (p / "build/file").write_bytes(b"a" * 16384)
        cache.prune_target(root, [], limit=0)
        self.assertTrue((root / "release").is_symlink())
        self.assertEqual(keep.read_bytes(), b"x" * 32768)

    def test_missing_target_and_wrong_path_shape(self):
        root = self.root / "claudex-native-latest-312/native-ui/target"
        self.assertEqual(cache.prune_target(root, [])["status"], "absent")
        for wrong in (root.parent, self.root / "unrelated/native-ui/target", self.root / "target"):
            with self.assertRaises(ValueError):
                cache.prune_target(wrong, [])

    def test_single_large_generation_is_not_a_permanent_exemption(self):
        root, profile = self.profile("debug")
        only = profile / "build/claudex-native-ui/0123456789abcdef"
        only.mkdir(parents=True)
        (only / "large").write_bytes(b"z" * 131072)
        result = cache.prune_target(root, [], limit=65536)
        self.assertEqual(result["status"], "pruned")
        self.assertLessEqual(result["bytes_after"], 65536)
        self.assertFalse(only.exists())
        self.assertTrue((profile / ".cargo-lock").exists())

    def test_small_overage_drops_examples_before_warm_dependencies(self):
        root, host = self.profile("release")
        dep = host / "build/dependency"
        dep.write_bytes(b"d" * 65536)
        _, debug = self.profile("debug")
        example = debug / "examples/review"
        example.parent.mkdir()
        example.write_bytes(b"e" * 65536)
        os.utime(host, (1, 1))
        report = cache.prune_target(root, [], limit=cache.allocated(root) - 16384)
        self.assertEqual(report["status"], "pruned")
        self.assertFalse(example.exists())
        self.assertEqual(dep.read_bytes(), b"d" * 65536)

    def test_root_link_and_inner_link_are_not_deletion_targets(self):
        root, p = self.profile("release")
        keep = self.root / "outside"
        keep.write_bytes(b"external")
        # APFS can store a short symlink inline without allocating any blocks.
        (p / "build/data").write_bytes(b"x" * 32768)
        link = p / "build/link"
        alternate = self.root / "alias/claudex-native-latest-312/native-ui/target"
        alternate.parent.mkdir(parents=True)
        try:
            link.symlink_to(keep)
            alternate.symlink_to(root, target_is_directory=True)
        except OSError as error:
            self.skipTest(str(error))
        with self.assertRaises(ValueError):
            cache.prune_target(alternate, [], limit=0)
        result = cache.prune_target(root, [], limit=0)
        self.assertEqual(result["status"], "deferred")
        self.assertTrue(link.is_symlink())
        self.assertEqual(keep.read_bytes(), b"external")

    def test_terminal_cache_receipt_on_nonzero_exit(self):
        if sys.version_info < (3, 11):
            self.skipTest("mac_candidate.py runs on the Python 3.11 controller")
        spec = importlib.util.spec_from_file_location("mac_candidate", Path(__file__).with_name("mac_candidate.py"))
        runner = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(runner)
        phases = runner.cache_reports(
            b'CLAUDEX_MAC_CACHE_BEFORE={"status":"below_limit","bytes_after":41}\n'
            b'CLAUDEX_MAC_CACHE_FINAL={"status":"pruned","bytes_after":13}\nCLAUDEX_MAC_EXIT=23\n'
        )
        self.assertEqual(phases["before"]["bytes_after"], 41)
        self.assertEqual(phases["final"]["bytes_after"], 13)
        self.assertEqual(runner.cache_reports(b"CLAUDEX_MAC_CACHE_FINAL=\xff")["final"]["status"], "error")
        self.assertEqual(runner.cache_reports(b"legacy build\n"), {})

    def test_failed_open_file_inventory_fails_closed(self):
        from unittest.mock import patch
        for code, stdout, stderr in [(1, b"nop", b""), (0, b"", b""),
                                      (0, b"n/tmp/any\0", b"incomplete")]:
            with patch.object(cache.subprocess, "run", return_value=subprocess.CompletedProcess(
                    ["lsof"], code, stdout=stdout, stderr=stderr)):
                with self.assertRaises(RuntimeError):
                    cache.open_paths()

    @unittest.skipUnless(sys.platform == "darwin", "requires Mac lsof and /private/tmp")
    def test_live_open_file_is_rechecked_after_close(self):
        with tempfile.TemporaryDirectory(prefix="claudex-cache-open-", dir="/private/tmp") as tmp:
            root = Path(tmp).resolve() / "claudex-native-latest-312/native-ui/target"
            p = root / "relay/release"
            (p / "build").mkdir(parents=True)
            (p / ".cargo-lock").touch()
            payload = p / "build/active file"
            payload.write_bytes(b"a" * 131072)
            with payload.open("rb") as stream:
                self.assertIn(payload, cache.open_paths())
                result = cache.prune_target(root, cache.open_paths(), limit=65536)
                self.assertEqual(result["status"], "deferred")
                self.assertEqual(stream.read(4), b"aaaa")
                self.assertTrue(payload.exists())
            self.assertEqual(cache.prune_target(root, cache.open_paths(), limit=65536)["status"], "pruned")
            self.assertFalse(payload.exists())

    @unittest.skipUnless(sys.platform == "darwin", "uses macOS candidate shell")
    def test_runner_prunes_before_build_on_success_and_on_failure(self):
        # Run the real lock, trap and maintenance sections without any application
        # compilation. Redirect both the lock and target to an isolated temp root.
        shell = Path(__file__).with_name("mac_candidate.sh").read_text(encoding="utf-8")
        cleaner = Path(cache.__file__).read_text(encoding="utf-8")
        for exit_code in (0, 23):
            with self.subTest(exit_code=exit_code), tempfile.TemporaryDirectory(
                    prefix="claudex-cache-run-", dir="/private/tmp") as tmp:
                base = Path(tmp).resolve()
                target = base / "claudex-native-latest-312/native-ui/target"
                before = target / "release/build/example"
                before.parent.mkdir(parents=True)
                (before.parent.parent / ".cargo-lock").touch()
                before.write_bytes(b"b" * 131072)
                source = base / "src/native-ui/tools"
                source.mkdir(parents=True)
                isolated = cleaner.replace('TMP = Path("/private/tmp")', f'TMP = Path("{base}")')
                self.assertIn(f'TMP = Path("{base}")', isolated)
                (source / "mac_cache.py").write_text(isolated.replace("LIMIT = 4 * 2**30", "LIMIT = 65536"))
                archive = base / "fake-source.tgz"
                with tarfile.open(archive, "w:gz") as bundle:
                    bundle.add(source.parent.parent, arcname=".")
                runner = (shell[:shell.index('cd "$stage"')]
                          + 'cd "$stage"\n'
                          + shell[shell.index("export CARGO_TARGET_DIR="):shell.index("prune_cache BEFORE cache-prune-before")]
                          + 'prune_cache BEFORE cache-prune-before\n'
                          + 'test ! -e "$CARGO_TARGET_DIR/release/build/example"\n'
                          + 'p="$CARGO_TARGET_DIR/aarch64-apple-darwin/release"\n'
                          + 'mkdir -p "$p/build"; touch "$p/.cargo-lock"\n'
                          + 'dd if=/dev/urandom of="$p/build/large" bs=131072 count=1 2>/dev/null\n'
                          + ('exit 23\n' if exit_code else shell[shell.rindex("prune_cache FINAL cache-prune"):shell.index("tar -czf ")]))
                runner = runner.replace("/tmp/claudex-native-", str(base) + "/claudex-native-")
                self.assertIn(f"export CARGO_TARGET_DIR={target}\n", runner)
                self.assertIn(f"lock={base}/claudex-native-candidate-build.lock\n", runner)
                command = ["/bin/sh", "-s", "--", str(archive),
                           hashlib.sha256(archive.read_bytes()).hexdigest(), "cache-fixture-001122334455"]
                result = subprocess.run(command, input=runner, capture_output=True, text=True, cwd=base)
                self.assertEqual(result.returncode, exit_code, result.stderr)
                for phase in ("BEFORE", "FINAL"):
                    matches = [line for line in result.stdout.splitlines()
                               if line.startswith("CLAUDEX_MAC_CACHE_" + phase + "=")]
                    self.assertEqual(len(matches), 1, result.stdout)
                    self.assertEqual(json.loads(matches[0].split("=", 1)[1])["status"], "pruned")
                self.assertFalse((base / cache.LOCK.name).exists())
                self.assertLessEqual(cache.allocated(target), 65536)

    def candidate(self):
        token="claudex-999-0123456789ab";base=self.root/("claudex-native-"+token)
        stage=Path(str(base)+".Abcd1234");stage.mkdir()
        (stage/"source-manifest.json").write_text("{}")
        (stage/"receipt.json").write_text(json.dumps({"status":"PASS"}))
        artifact=Path(str(base)+"-result.tgz");artifact.write_bytes(b"received fixture")
        source=Path(str(base)+"-source.tgz");source.write_bytes(b"source")
        return base,token,stage,artifact,hashlib.sha256(artifact.read_bytes()).hexdigest()
    def test_prunes_only_old_package_outputs_and_keeps_open_files(self):
        root,rows=self.generated()
        other=root.parent/"other-package";other.mkdir();(other/"keep").write_text("keep")
        report=cache.prune_target(root.parents[2],[rows[0]/"out"],limit=0)
        self.assertEqual(report["removed"],3)
        self.assertTrue(rows[0].exists())
        self.assertTrue(rows[4].exists())
        self.assertTrue((other/"keep").exists())
    def test_threshold_does_not_prune_a_small_cache(self):
        root,rows=self.generated()
        self.assertEqual(cache.prune_target(root.parents[2],[])["removed"],0)
        self.assertTrue(all(p.exists() for p in rows))
    def test_wrong_root_is_never_pruned(self):
        with self.assertRaises(ValueError):
            cache.prune_target(self.root,[],limit=0)
    def test_received_digest_is_required_before_deleting(self):
        base,token,stage,artifact,digest=self.candidate()
        with self.assertRaises(ValueError):
            cache.cleanup_received(base,token,"0"*64,[],tmp=self.root)
        self.assertTrue(stage.exists() and artifact.exists())
        report=cache.cleanup_received(base,token,digest,[],tmp=self.root)
        self.assertEqual(report["removed_stages"],1)
        self.assertFalse(stage.exists() or artifact.exists())
    def test_running_log_keeps_the_whole_candidate(self):
        base,token,stage,artifact,digest=self.candidate()
        report=cache.cleanup_received(base,token,digest,[stage/"live-install.log"],tmp=self.root)
        self.assertEqual(report["reason"],"open_files")
        self.assertTrue(stage.exists() and artifact.exists())
    def test_explicit_retention_and_escape(self):
        base,token,stage,artifact,digest=self.candidate()
        self.assertEqual(cache.cleanup_received(base,token,digest,[],True,self.root)["status"],"retained")
        with self.assertRaises(ValueError):
            cache.cleanup_received(self.root.parent/base.name,token,digest,[],tmp=self.root)
        self.assertTrue(stage.exists())

if __name__=="__main__":
    unittest.main()
