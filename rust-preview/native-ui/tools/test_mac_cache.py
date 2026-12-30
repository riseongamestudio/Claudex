"""Scoped filesystem fixtures: no Mac, compiler cache or live stage access."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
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
        root=self.root/"target/debug/build/claudex-native-ui"
        root.mkdir(parents=True)
        rows=[]
        for i in range(5):
            p=root/f"{i:016x}";p.mkdir();(p/"out").write_bytes(b"fixture"*1000)
            os.utime(p,(i+1,i+1));rows.append(p)
        return root, rows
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
        report=cache.prune_generated(root,[rows[0]/"out"],keep=2,limit=0)
        self.assertEqual(report["removed"],2)
        self.assertTrue(rows[0].exists())
        self.assertTrue(rows[3].exists() and rows[4].exists())
        self.assertTrue((other/"keep").exists())
    def test_threshold_does_not_prune_a_small_cache(self):
        root,rows=self.generated()
        self.assertEqual(cache.prune_generated(root,[],keep=1)["removed"],0)
        self.assertTrue(all(p.exists() for p in rows))
    def test_wrong_root_is_never_pruned(self):
        with self.assertRaises(ValueError):
            cache.prune_generated(self.root,[],keep=1,limit=0)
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
