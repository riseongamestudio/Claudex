"""Process-loss and recovery invariants, isolated from user registrations."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from uuid import uuid4

from worker_recovery import verify_recovery, validate_proof, confirm_native_terminal
from worker_lifecycle import WorkerLifecycle
import test_worker_recovery as fixtures


class CrashTests(unittest.TestCase):
    def prepare(self, root, active=False, stop=False):
        cfg = fixtures.Tests().fixture(root)
        cfg["codex_home"] = str(root)
        tid = cfg["thread_id"]
        turn = str(uuid4())
        for name in ["status.json", "worker-status.json"]:
            f = root / name
            row = json.loads(f.read_text())
            if name == "status.json":
                row.update(status="active" if active else "idle", turn_id=turn if active else None,
                           process_identity={"token": "windows:11"},
                           engine_identity={"pid": 12346, "token": "windows:12"}, host_closed=stop)
            else:
                row.update(state="active" if active else "idle", events=[], sequence=0,
                           last_terminal=None, current_turn={"id": turn, "final_answer_available": False}
                           if active else None)
            f.write_text(json.dumps(row))
        folder = root / "sessions"
        folder.mkdir()
        items = [("session_meta", {"id":tid}), ("event_msg", {"type":"task_started", "turn_id":turn})]
        if active:
            items.append(("event_msg", {"type":"turn_aborted", "turn_id":turn, "reason":"interrupted"}))
        else:
            items.append(("event_msg", {"type":"task_complete","turn_id":turn}))
        items.append(("event_msg", {"type":"thread_settings_applied"}))
        f = folder / ("rollout-" + tid + ".jsonl")
        f.write_text("".join(json.dumps({"type":k,"payload":v}) + chr(10) for k,v in items))
        return cfg, turn

    def test_thirteen_rebooted_idle_adoptions_restore_without_input(self):
        for _ in range(13):
            with TemporaryDirectory() as folder:
                root = Path(folder)
                cfg, turn = self.prepare(root)
                result = verify_recovery(root, cfg, absent=lambda _: True)
                self.assertEqual(result["completed_turn_id"], turn)
                self.assertNotIn("interrupted_turn_id", result)
                self.assertIsInstance(result["rollout_evidence"]["mtime_ns"], str)
                path = root / "proof.json"
                path.write_text(json.dumps(result))
                with patch.dict("os.environ", CODEX_HOME=folder):
                    valid = validate_proof(root, path, **{k: cfg[k] for k in
                        ("thread_id","name","model","effort","process_memory_bytes")}, absent=lambda _: True)
                self.assertEqual(valid, result)

    def test_pid_reuse_does_not_kill_or_trust_an_unrelated_process(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            cfg, _ = self.prepare(root)
            for token, allowed in [("windows:13",True),("windows:11",False),("windows:12",False),(None,False)]:
                with patch("worker_health.process_identity",return_value={"state":"alive","token":token}):
                    if allowed:
                        self.assertTrue(verify_recovery(root,cfg,absent=lambda _:False)["verified"])
                    else:
                        with self.assertRaises(RuntimeError):
                            verify_recovery(root,cfg,absent=lambda _:False)

    def test_closed_or_stopped_workers_never_restart(self):
        for stopped in [True,False]:
            with TemporaryDirectory() as folder:
                root = Path(folder)
                cfg, _ = self.prepare(root, active=True, stop=stopped)
                if not stopped:
                    WorkerLifecycle(root,cfg["thread_id"]).control("stop")
                with self.assertRaises(RuntimeError):
                    verify_recovery(root,cfg,absent=lambda _:True)

    def test_interrupted_only_same_turn_and_superseded_on_new_input(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            cfg, turn = self.prepare(root,active=True)
            proof = verify_recovery(root, cfg, absent=lambda _:True)
            self.assertEqual(proof["interrupted_turn_id"],turn)
            class Native:
                def rpc(self,method,params):
                    return {"data":[{"id":turn,"status":"interrupted"}]}
            receipt = confirm_native_terminal(Native(), proof, {"thread":{"id":cfg["thread_id"]},
                                               "model":cfg["model"],"reasoningEffort":cfg["effort"]})
            self.assertFalse(receipt["input_replayed"])
            life = WorkerLifecycle(root,cfg["thread_id"],dispatch=lambda *_:self.fail("superseded retry"))
            try:
                life.recover_crash(turn)
                self.assertEqual(life.snapshot()["retry"]["state"],"waiting")
                self.assertTrue(life.before_input(str(uuid4())))
                self.assertEqual(life.snapshot()["retry"]["state"],"none")
                self.assertIsNone(life.retry_due())
            finally:
                life.close()
