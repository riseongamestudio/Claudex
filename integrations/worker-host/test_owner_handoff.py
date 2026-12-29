"""Offline owner handoff tests. No daemon or live Codex process is contacted."""
import json
import os
from pathlib import Path
import tempfile
import unittest
import uuid
from unittest.mock import patch
from owner_handoff import release_owner, verify_release
from worker_host import Host


class Fake:
    def __init__(self, thread, model, effort, loaded='notLoaded'):
        self.thread, self.model, self.effort, self.loaded = thread, model, effort, loaded
        self.calls = []
        self.closed = False

    def rpc(self, method, params):
        self.calls.append((method, params))
        if method == 'thread/read':
            return {'thread': {'id': self.thread, 'status': {'type': self.loaded}}}
        if method == 'thread/resume':
            return {'thread': {'id': self.thread}, 'model': self.model, 'reasoningEffort': self.effort}
        return {}

    def send(self, _):
        pass

    def close(self):
        self.closed = True


class Tests(unittest.TestCase):
    def rows(self):
        return {10: {'pid': 10, 'parent': 1, 'start': 'runner'},
                20: {'pid': 20, 'parent': 10, 'start': 'old-server', 'server': True, 'same_user': True},
                30: {'pid': 30, 'parent': 10, 'start': 'cli'},
                40: {'pid': 40, 'parent': 30, 'start': 'proof'}}

    def test_runner_can_offer_but_model_tools_and_unrelated_processes_cannot(self):
        rows = self.rows()
        owner = release_owner(20, 40, rows)
        self.assertEqual(owner, {'pid': 20, 'start': 'old-server', 'runner_pid': 10, 'runner_start': 'runner'})
        rows[30]['parent'] = 20
        with self.assertRaisesRegex(RuntimeError, 'owning runner'):
            release_owner(20, 40, rows)
        rows[30]['parent'] = 99
        with self.assertRaises(RuntimeError):
            release_owner(20, 40, rows)

    def test_wrong_user_nonserver_and_unreadable_owner_are_refused(self):
        for patch_value in ({'same_user': False}, {'same_user': None}, {'server': False}, {'start': ''}):
            rows = self.rows()
            rows[20].update(patch_value)
            with self.subTest(patch=patch_value), self.assertRaises(RuntimeError):
                release_owner(20, 40, rows)
        with self.assertRaises(RuntimeError):
            release_owner(999, 40, self.rows())

    def test_consent_does_not_count_as_release_until_both_server_and_runner_exit(self):
        rows = self.rows()
        ticket = {'thread_id': str(uuid.uuid4()), 'operation_id': str(uuid.uuid4()), 'owner': release_owner(20, 40, rows)}
        with self.assertRaisesRegex(RuntimeError, 'app-server is still alive'):
            verify_release(ticket, rows)
        del rows[20]
        with self.assertRaisesRegex(RuntimeError, 'runner is still alive'):
            verify_release(ticket, rows)
        del rows[10]
        self.assertTrue(verify_release(ticket, rows)['released'])
        rows[20] = {'pid': 20, 'start': 'reused-pid'}
        rows[10] = {'pid': 10, 'start': 'reused-runner'}
        self.assertTrue(verify_release(ticket, rows)['released'])

    def make_host(self, root, *, desktop=False, live=None, returned_model='gpt-6.3-astra', loaded='notLoaded'):
        ticket = {'v': 1, 'kind': 'runner-release', 'thread_id': str(uuid.uuid4()), 'operation_id': str(uuid.uuid4()),
                  'cwd': str(Path(root).resolve()), 'name': 'Example Lead', 'model': 'gpt-6.3-astra', 'effort': 'high',
                  'codex_home': str(Path(root).resolve()),
                  'owner': {'pid': 20, 'start': 'old-server', 'runner_pid': 10, 'runner_start': 'runner'}}
        file = Path(root) / 'release.json'
        file.write_text(json.dumps(ticket), encoding='utf-8')
        fake = Fake(ticket['thread_id'], returned_model, ticket['effort'], loaded)
        sessions = Path(root) / 'sessions'
        sessions.mkdir()
        (sessions / ('rollout-test-' + ticket['thread_id'] + '.jsonl')).write_text(json.dumps({
            'type': 'session_meta', 'payload': {'id': ticket['thread_id'], 'source': 'vscode',
            'originator': 'Codex Desktop' if desktop else 'runner'}}) + '\n')
        with patch.dict(os.environ, CODEX_HOME=str(root)), patch('owner_handoff.snapshot', return_value=live or {}):
            host = Host(Path(root) / 'host', ticket['name'], ticket['model'], ticket['effort'], root,
                        lambda _: fake, thread_id=ticket['thread_id'], claim_unowned=True, handoff_file=file)
        return host, fake, ticket

    def test_never_adopt_existing_desktop_even_when_unloaded(self):
        with tempfile.TemporaryDirectory() as root, self.assertRaisesRegex(RuntimeError, 'Desktop'):
            self.make_host(root, desktop=True)

    def test_adopt_resumes_same_uuid_without_model_overrides_or_user_message(self):
        with tempfile.TemporaryDirectory() as root:
            host, fake, ticket = self.make_host(root)
            try:
                self.assertEqual(host.thread_id, ticket['thread_id'])
                self.assertEqual((host.model, host.effort), ('gpt-6.3-astra', 'high'))
                resumes = [params for method, params in fake.calls if method == 'thread/resume']
                self.assertEqual(len(resumes), 1)
                self.assertEqual(set(resumes[0]), {'threadId', 'excludeTurns', 'config'})
                self.assertEqual(resumes[0]['threadId'], ticket['thread_id'])
                self.assertIs(resumes[0]['excludeTurns'], True)
                self.assertEqual(resumes[0]['config']['shell_environment_policy']['inherit'], 'none')
                self.assertFalse(any(method in ('thread/start', 'turn/start', 'turn/steer') for method, _ in fake.calls))
                life = json.loads((Path(root) / 'host/lifecycle.json').read_text())
                self.assertEqual(life, {'status': 'adopted', 'thread_id': ticket['thread_id'], 'handoff_id': ticket['operation_id']})
            finally:
                host.close()

    def test_notloaded_is_not_consent_when_old_process_exists(self):
        with tempfile.TemporaryDirectory() as root, self.assertRaisesRegex(RuntimeError, 'still alive'):
            self.make_host(root, live={20: {'pid': 20, 'start': 'old-server'}})

    def test_resume_configuration_mismatch_is_not_silently_changed(self):
        with tempfile.TemporaryDirectory() as root, self.assertRaisesRegex(RuntimeError, 'model/effort differ'):
            self.make_host(root, returned_model='gpt-6.1-sol')
        with tempfile.TemporaryDirectory() as root, self.assertRaisesRegex(RuntimeError, 'another owner'):
            self.make_host(root, loaded='active')


if __name__ == '__main__':
    unittest.main()
