"""Lossless async-question cache migration without replaying transcript bodies."""
import copy
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import struct
import sys
import tempfile
import tracemalloc
import unittest
from unittest.mock import patch
import uuid

APP = Path(__file__).resolve().parents[1] / 'app'
sys.path.insert(0, str(APP))
spec = importlib.util.spec_from_file_location('async_question_cache_fixture', APP / 'server.py')
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
TS = '2026-12-13T02:00:00.000Z'


def record(kind, payload):
    return (json.dumps({'timestamp': TS, 'type': kind, 'payload': payload},
                       ensure_ascii=False, separators=(',', ':')) + '\n').encode('utf-8')


def message(text):
    return record('response_item', {'type': 'message', 'role': 'user',
                                     'content': [{'type': 'input_text', 'text': text}]})


def question(identifier, questions):
    return record('event_msg', {'type': 'item_completed', 'thread_id': identifier, 'turn_id': 'question-turn',
                                'item': {'type': 'AgentMessage', 'id': 'call_migration', 'questions': questions}})


def rewrite_legacy(cache, path):
    target = cache.path(path)
    blob = target.read_bytes()
    size = struct.unpack('<I', blob[40:44])[0]
    metadata = json.loads(blob[44:44 + size])
    metadata.pop('async_question_schema_metadata')
    metadata['state']['async_questions'] = {}
    encoded = json.dumps(metadata, ensure_ascii=False, separators=(',', ':')).encode('utf-8')
    index = blob[44 + size:]
    payload = struct.pack('<I', len(encoded)) + encoded + index
    target.write_bytes(cache.MAGIC + hashlib.sha256(payload).digest() + payload)
    return metadata, index


class AsyncQuestionCacheMigration(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='cockdex-question-cache-')
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.identifier = str(uuid.uuid4())
        self.path = self.root / ('rollout-' + self.identifier + '.jsonl')
        self.cache = m.SessionCache(self.root / 'cache')

    def fixture(self, questions, after=b'', large=False, source='vscode', parent=None):
        metadata = {'id': self.identifier, 'originator': 'Codex Desktop', 'source': source, 'cwd': 'C:/fixture'}
        if parent:
            metadata['parent_thread_id'] = parent
        body = record('session_meta', metadata) + message('Original user request')
        body += record('event_msg', {'type': 'task_started', 'turn_id': 'question-turn'})
        body += question(self.identifier, questions)
        body += record('event_msg', {'type': 'item_completed', 'thread_id': self.identifier,
                                     'turn_id': 'question-turn', 'item': {
                                         'type': 'AgentMessage', 'id': 'ordinary-message',
                                         'text': 'Ordinary assistant body: "questions": [ is quoted text', 'questions': None}})
        if large:
            # The still-live question is much older than the old 512 KiB suffix.
            body += record('response_item', {'type': 'function_call_output', 'call_id': 'irrelevant',
                                             'output': 'A' * (12 * 1024 * 1024)})
        self.path.write_bytes(body + after)
        session = m.Session(self.path, self.path.stat())
        session.read(self.path.stat())
        self.cache.save(session, self.path.stat())
        old, index = rewrite_legacy(self.cache, self.path)
        return session, old, index

    def test_missing_marker_recovers_rejected_nine_question_batch_without_reindex(self):
        original, metadata, index = self.fixture([{'title': f'Question {i}', 'options': ['Yes', 'No']}
                                                  for i in range(9)], large=True)
        with (patch.object(m.Session, 'consume', side_effect=AssertionError('Full transcript replay')),
              patch.object(m.Session, 'history', side_effect=AssertionError('Indexed transcript replay'))):
            restored = self.cache.load(self.path, self.path.stat())
        self.assertIsNotNone(restored)
        self.assertEqual(restored.async_questions, original.async_questions)
        self.assertEqual(len(next(iter(restored.async_questions.values()))['params']['questions']), 9)
        self.assertEqual(restored.entry_offsets.tobytes(), index)
        self.assertEqual(restored.offset, original.offset)
        self.assertEqual(restored.entries_seen, original.entries_seen)
        self.assertEqual(list(restored.timeline), metadata['timeline'])

    def test_long_title_and_duplicate_choices_are_recovered_exactly(self):
        questions = [{'title': '問' * 1501, 'options': ['', 'Same', 'Same', ' Long label ' + 'x' * 501]}]
        original, _, index = self.fixture(questions)
        restored = self.cache.load(self.path, self.path.stat())
        self.assertEqual(restored.async_questions, original.async_questions)
        self.assertEqual(restored.entry_offsets.tobytes(), index)

    def test_replied_and_cancelled_questions_remain_resolved(self):
        for tail in (message('<send_user_message_question_reply>\n[]\n</send_user_message_question_reply>'),
                     record('event_msg', {'type': 'user_message', 'message': 'Answered on Desktop'}),
                     record('event_msg', {'type': 'turn_aborted'}),
                     record('event_msg', {'type': 'task_aborted'}),
                     record('event_msg', {'type': 'shutdown_complete'}),
                     record('event_msg', {'type': 'task_started', 'turn_id': 'next-turn'})):
            with self.subTest(tail=tail[:100]):
                _, _, index = self.fixture([{'title': 'Q' * 1501}], after=tail)
                restored = self.cache.load(self.path, self.path.stat())
                self.assertIsNotNone(restored)
                self.assertFalse(restored.async_questions)
                self.assertEqual(restored.entry_offsets.tobytes(), index)

    def test_no_append_save_writes_marker_and_next_load_does_not_replay(self):
        _, _, index = self.fixture([{'title': 'Q' * 1501}])
        old_blob = self.cache.path(self.path).read_bytes()
        restored = self.cache.load(self.path, self.path.stat())
        self.assertTrue(restored.cache_async_question_upgrade_pending)
        self.cache.save(restored, self.path.stat())
        blob = self.cache.path(self.path).read_bytes()
        self.assertNotEqual(blob, old_blob)
        size = struct.unpack('<I', blob[40:44])[0]
        metadata = json.loads(blob[44:44 + size])
        self.assertIs(metadata['async_question_schema_metadata'], True)
        self.assertEqual(blob[44 + size:], index)
        with patch.object(m.Session, 'recover_desktop_questions', side_effect=AssertionError('Repeated migration')):
            warm = self.cache.load(self.path, self.path.stat())
        self.assertEqual(warm.async_questions, restored.async_questions)
        self.cache.save(warm, self.path.stat())
        self.assertEqual(self.cache.path(self.path).read_bytes(), blob)

    def test_irrelevant_large_tool_bodies_are_never_json_parsed_and_memory_is_bounded(self):
        original, _, _ = self.fixture([{'title': 'Q' * 1501}], large=True)
        replay = m.Session(self.path, self.path.stat())
        replay.id = self.identifier
        loads, parsed = m.json.loads, []
        def selective(raw, *args, **kwargs):
            parsed.append(len(raw))
            self.assertNotIn(b'"function_call_output"', raw if isinstance(raw, bytes) else raw.encode())
            self.assertNotIn(b'ordinary-message', raw if isinstance(raw, bytes) else raw.encode())
            return loads(raw, *args, **kwargs)
        tracemalloc.start()
        try:
            with patch.object(m.json, 'loads', side_effect=selective):
                self.assertTrue(replay.recover_desktop_questions(0, original.offset, reset=True))
            _, peak = tracemalloc.get_traced_memory()
        finally:
            tracemalloc.stop()
        self.assertLess(peak, 1024 * 1024)
        self.assertLess(max(parsed), 10000)
        self.assertEqual(replay.async_questions, original.async_questions)

    def test_partial_tail_is_excluded_at_exact_cached_offset(self):
        original, _, index = self.fixture([{'title': 'Q' * 1501}], after=b'{"type":')
        self.assertLess(original.offset, self.path.stat().st_size)
        restored = self.cache.load(self.path, self.path.stat())
        self.assertIsNotNone(restored)
        self.assertEqual(restored.async_questions, original.async_questions)
        self.assertEqual(restored.entry_offsets.tobytes(), index)
        before = copy.deepcopy(restored.async_questions)
        self.assertFalse(restored.recover_desktop_questions(0, self.path.stat().st_size, reset=True))
        self.assertEqual(restored.async_questions, before)
        self.assertFalse(restored.recover_desktop_questions(1, original.offset))

    def test_source_change_during_replay_rejects_cache_without_committing_question_state(self):
        original, _, _ = self.fixture([{'title': 'Q' * 1501}])
        probe = m.desktop_question_replay_header
        changed = False
        def mutate(prefix):
            nonlocal changed
            if not changed:
                current = self.path.stat()
                os.utime(self.path, ns=(current.st_atime_ns, current.st_mtime_ns + 1000000))
                changed = True
            return probe(prefix)
        before = copy.deepcopy(original.async_questions)
        with patch.object(m, 'desktop_question_replay_header', side_effect=mutate):
            self.assertFalse(original.recover_desktop_questions(0, original.offset, reset=True))
        self.assertEqual(original.async_questions, before)
        # The cache caller's exact stat is also checked before the first replay.
        self.assertIsNone(self.cache.load(self.path, self.path.stat()))

    def test_suffix_replay_keeps_existing_discard_first_semantics(self):
        original, _, _ = self.fixture([{'title': 'Q'}])
        end = original.offset
        replay = m.Session(self.path, self.path.stat())
        self.assertTrue(replay.recover_desktop_questions(5, end, discard_first=True))
        self.assertEqual(replay.async_questions, original.async_questions)

    def test_non_desktop_and_subagent_checkpoints_do_not_run_migration(self):
        for source in ('exec', 'subagent'):
            with self.subTest(source=source):
                self.fixture([{'title': 'Q' * 1501}], source=source)
                with patch.object(m.Session, 'recover_desktop_questions', side_effect=AssertionError('Wrong owner migration')):
                    restored = self.cache.load(self.path, self.path.stat())
                self.assertIsNotNone(restored)
                self.assertFalse(restored.async_questions)

    def test_file_replacement_is_rejected_without_mutating_pending_state(self):
        original, _, _ = self.fixture([{'title': 'Q' * 1501}])
        before = copy.deepcopy(original.async_questions)
        content = self.path.read_bytes()
        self.path.rename(self.root / 'previous-source.jsonl')
        self.path.write_bytes(content)
        self.assertFalse(original.recover_desktop_questions(0, original.offset, reset=True))
        self.assertEqual(original.async_questions, before)

    def test_unclassifiable_metadata_fails_closed_without_committing_prefix(self):
        original, _, _ = self.fixture([{'title': 'Q' * 1501}])
        before = copy.deepcopy(original.async_questions)
        with self.path.open('ab') as stream:
            stream.write(b'{"type":"event_msg","payload":{"message":"unclassified", "type":"user_message"}}\n')
        self.assertFalse(original.recover_desktop_questions(0, self.path.stat().st_size, reset=True))
        self.assertEqual(original.async_questions, before)


if __name__ == '__main__':
    unittest.main(verbosity=2)
