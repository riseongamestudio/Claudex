"""Full saved-exec JSONL capture: offline fixtures, no gateway or native work."""
import contextlib
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
spec = importlib.util.spec_from_file_location('worker_capture_streaming_cli', ROOT / 'scripts/cockdex-worker.py')
cli = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cli)


def line(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode('utf-8') + b'\n'


class CaptureStreaming(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='cockdex-capture-streaming-')
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.home = self.root / 'home'
        (self.home / 'sessions').mkdir(parents=True)
        self.worker = str(uuid.uuid4())
        self.started = {'type': 'thread.started', 'thread_id': self.worker}
        self.source = self.root / 'original.stdout.jsonl'
        self.output = self.root / 'outputs'
        self.output.mkdir()
        self.started_file = self.output / 'started.json'
        self.evidence_file = self.output / 'evidence.json'
        self.rollout = self.home / 'sessions' / ('rollout-' + self.worker + '.jsonl')
        self.rollout.write_bytes(line({'type': 'session_meta', 'payload': {
            'id': self.worker, 'source': 'exec', 'originator': 'Codex Desktop', 'cli_version': '0.177.1'}}))

    def invoke(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            status = cli.main(['--codex-home', str(self.home), 'capture',
                               '--exec-jsonl', str(self.source), '--thread-started-file', str(self.started_file),
                               '--evidence-file', str(self.evidence_file)])
        return status, json.loads(output.getvalue())

    def rejects(self, raw, code):
        self.source.write_bytes(raw)
        self.assertEqual(self.invoke(), (2, {'error': code,
                         'retry': 'Use the same registration/event files; never generate a replacement UUID after uncertain delivery.'}))
        self.assertEqual(list(self.output.iterdir()), [], 'Failed capture published partial evidence')

    def test_large_multibyte_complete_stream_and_hash(self):
        event = {'type': 'item.completed', 'item': {'type': 'command_execution', 'aggregated_output': '問🙂\n' * 40000}}
        raw = b'\xef\xbb\xbf' + line(self.started) + line(event) * 6 + b'\n'
        self.assertGreater(len(raw), 1024 * 1024)
        self.source.write_bytes(raw)
        status, evidence = self.invoke()
        self.assertEqual(status, 0)
        self.assertEqual(evidence['worker_thread_id'], self.worker)
        self.assertEqual(evidence['executor_launch_metadata']['originator'], 'Codex Desktop')
        self.assertEqual(evidence['executor_stdout'], {'path': str(self.source), 'bytes': len(raw),
                                                     'sha256': hashlib.sha256(raw).hexdigest()})
        self.assertEqual(self.source.read_bytes(), raw)
        self.assertEqual(json.loads(self.started_file.read_text()), self.started)
        self.assertEqual(self.invoke(), (status, evidence))

    def test_late_second_started_event_is_not_ignored(self):
        self.rejects(line(self.started) + line({'type': 'item.completed', 'output': 'x' * 20000}) * 70 +
                     line(self.started), 'ambiguous_executor_started_event')

    def test_nested_and_quoted_started_are_not_identities(self):
        self.source.write_bytes(line(self.started) + line({'type': 'item.completed', 'nested': self.started,
                                                          'output': json.dumps(self.started)}))
        self.assertEqual(self.invoke()[0], 0)

    def test_observed_native_web_search_duplicate_id_is_opaque(self):
        for event_type in ('item.started', 'item.completed'):
            raw = ('{"type":"' + event_type + '","item":{"type":"web_search","id":"first","id":"second",'
                   '"nested":{"type":"thread.started","thread_id":"' + str(uuid.uuid4()) + '"}}}').encode()
            with self.subTest(event_type=event_type):
                self.assertIsNone(cli.executor_event(raw))
                self.source.write_bytes(line(self.started) + raw + b'\n')
                self.assertEqual(self.invoke()[0], 0)
                for output in self.output.iterdir():
                    output.unlink()

    def test_web_search_duplicate_id_never_supplies_started_identity(self):
        self.rejects(b'{"type":"item.completed","item":{"type":"web_search","id":"a","id":"b",'
                     b'"nested":{"type":"thread.started","thread_id":"' + self.worker.encode() + b'"}}}\n',
                     'executor_started_event_required')

    def test_duplicate_compatibility_does_not_hide_late_started(self):
        raw = b'{"type":"item.completed","item":{"type":"web_search","id":"a","id":"b"}}\n'
        self.rejects(line(self.started) + raw + line(self.started), 'ambiguous_executor_started_event')

    def test_duplicate_keys_outside_exact_native_shape_reject(self):
        fixtures = [
            b'{"type":"thread.started","thread_id":"a","thread_id":"b"}',
            b'{"type":"item.completed","type":"thread.started","item":{"type":"web_search","id":"a","id":"b"}}',
            b'{"type":"item.completed","type":"item.completed","item":{"type":"web_search","id":"a","id":"b"}}',
            b'{"type":"item.completed","item":{"type":"web_search","type":"web_search","id":"a","id":"b"}}',
            b'{"type":"item.completed","item":{"type":"command_execution","id":"a","id":"b"}}',
            b'{"type":"item.updated","item":{"type":"web_search","id":"a","id":"b"}}',
            b'{"type":"item.completed","item":{"type":"web_search","id":"a","id":"b","id":"c"}}',
            b'{"type":"item.completed","item":{"type":"web_search","id":"","id":"b"}}',
            b'{"type":"item.completed","item":{"type":"web_search","id":1,"id":"b"}}',
            b'{"type":"item.completed","item":{"type":"web_search","id":null,"id":"b"}}',
            b'{"type":"item.completed","item":{"type":"web_search","id":"a","id":"b","x":1,"x":2}}',
            b'{"type":"item.completed","item":{"type":"web_search","id":"a","id":"b","nested":{"id":"c","id":"d"}}}',
            b'{"type":"item.completed","item":{"type":"web_search","other":{"id":"a","id":"b"}}}',
            b'{"type":"item.completed","nested":{"item":{"type":"web_search","id":"a","id":"b"}}}',
            b'{"type":"item.completed","items":[{"type":"web_search","id":"a","id":"b"}]}',
            b'{"type":"thread.started","item":{"type":"web_search","id":"a","id":"b"}}',
        ]
        for raw in fixtures:
            with self.subTest(fixture=raw):
                self.rejects(line(self.started) + raw + b'\n', 'duplicate_json_key')

    def test_only_nested_or_quoted_started_is_rejected(self):
        self.rejects(line({'nested': self.started, 'output': json.dumps(self.started)}),
                     'executor_started_event_required')

    def test_invalid_or_truncated_json_even_after_real_started_rejects(self):
        for suffix in (b'{"type":', b'not json\n', b'{"x":NaN}\n', b'{"x":1e999}\n', b'{"x":"\xff"}\n',
                       b'{"x":1,"x":2}\n', b'\xff\n'):
            with self.subTest(suffix=suffix):
                self.rejects(line(self.started) + suffix,
                             'duplicate_json_key' if suffix == b'{"x":1,"x":2}\n' else 'invalid_executor_jsonl')

    def test_oversized_single_event_is_bounded(self):
        self.rejects(line(self.started) + line({'output': 'x' * cli.MAX_EXECUTOR_EVENT_BYTES}),
                     'executor_stdout_event_too_large')

    def test_exact_event_budget_and_unterminated_final_valid_event(self):
        prefix, suffix = b'{"output":"', b'"}'
        final = prefix + b'x' * (cli.MAX_EXECUTOR_EVENT_BYTES - len(prefix) - len(suffix)) + suffix
        self.source.write_bytes(line(self.started) + final)
        self.assertEqual(self.invoke()[0], 0)

    def test_same_file_append_during_scan_rejects_without_publication(self):
        self.source.write_bytes(line(self.started))
        original = cli.executor_event
        def mutate(raw):
            value = original(raw)
            with self.source.open('ab') as stream:
                stream.write(b'\n')
            return value
        with patch.object(cli, 'executor_event', side_effect=mutate):
            self.assertEqual(self.invoke()[1]['error'], 'executor_stdout_changed')
        self.assertEqual(list(self.output.iterdir()), [])

    def test_named_file_replacement_during_scan_rejects(self):
        raw = line(self.started)
        self.source.write_bytes(raw)
        original = cli.executor_stdout_identity
        calls = []
        def replaced_name(path):
            value = original(path)
            calls.append(path)
            # Windows refuses replacing an open ordinary file. Emulate the
            # final named-file stat returning another inode, as allowed by
            # platforms/open modes that support replacement during reads.
            return value if len(calls) == 1 else (value[0], value[1] + 1, *value[2:])
        with patch.object(cli, 'executor_stdout_identity', side_effect=replaced_name):
            self.assertEqual(self.invoke()[1]['error'], 'executor_stdout_changed')
        self.assertEqual(list(self.output.iterdir()), [])

    def test_more_than_old_line_count_limit_remains_valid(self):
        self.source.write_bytes(line(self.started) + b'{"type":"item.completed"}\n' * 100001)
        self.assertEqual(self.invoke()[0], 0)

    def test_change_after_scan_during_provenance_check_rejects(self):
        self.source.write_bytes(line(self.started))
        original = cli.verify_executor_rollout
        def mutate(*args, **kwargs):
            value = original(*args, **kwargs)
            with self.source.open('ab') as stream:
                stream.write(b'\n')
            return value
        with patch.object(cli, 'verify_executor_rollout', side_effect=mutate):
            self.assertEqual(self.invoke()[1]['error'], 'executor_stdout_changed')
        self.assertEqual(list(self.output.iterdir()), [])

    def test_provenance_failure_has_no_new_outputs(self):
        self.rollout.write_bytes(line({'type': 'session_meta', 'payload': {
            'id': self.worker, 'source': 'desktop', 'originator': 'Codex Desktop'}}))
        self.rejects(line(self.started), 'worker_executor_identity_mismatch')

    def test_evidence_conflict_does_not_publish_started(self):
        self.source.write_bytes(line(self.started))
        self.evidence_file.write_text('{"worker_thread_id":"wrong"}')
        original = self.evidence_file.read_bytes()
        self.assertEqual(self.invoke()[1]['error'], 'executor_evidence_conflict')
        self.assertFalse(self.started_file.exists())
        self.assertEqual(self.evidence_file.read_bytes(), original)

    def test_alias_output_paths_reject_before_publication(self):
        self.source.write_bytes(line(self.started))
        self.evidence_file = self.started_file
        self.assertEqual(self.invoke()[1]['error'], 'invalid_output_path')
        self.assertEqual(list(self.output.iterdir()), [])

    def test_missing_evidence_parent_rejects_before_publication(self):
        self.source.write_bytes(line(self.started))
        self.evidence_file = self.output / 'missing' / 'evidence.json'
        self.assertEqual(self.invoke()[1]['error'], 'invalid_output_path')
        self.assertEqual(list(self.output.iterdir()), [])

    def test_second_publication_failure_rolls_back_only_new_started(self):
        self.source.write_bytes(line(self.started))
        original = cli.private_json
        def failed_evidence(path, value, **kwargs):
            if path == self.evidence_file:
                raise OSError('fixture publication failure')
            return original(path, value, **kwargs)
        with patch.object(cli, 'private_json', side_effect=failed_evidence):
            self.assertEqual(self.invoke()[0], 2)
        self.assertEqual(list(self.output.iterdir()), [])

    def test_legacy_evidence_upgrades_without_changing_binding(self):
        self.source.write_bytes(line(self.started))
        status, evidence = self.invoke()
        del evidence['executor_stdout']
        self.evidence_file.write_text(json.dumps(evidence))
        self.assertEqual(self.invoke()[0], 0)
        self.assertIn('executor_stdout', json.loads(self.evidence_file.read_text()))

    def test_recorded_hash_rejects_different_complete_source_on_retry(self):
        self.source.write_bytes(line(self.started))
        self.assertEqual(self.invoke()[0], 0)
        before = {path.name: path.read_bytes() for path in self.output.iterdir()}
        self.source.write_bytes(line(self.started) + b'\n')
        self.assertEqual(self.invoke()[1]['error'], 'executor_evidence_conflict')
        self.assertEqual({path.name: path.read_bytes() for path in self.output.iterdir()}, before)


if __name__ == '__main__':
    unittest.main(verbosity=2)
