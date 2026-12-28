"""No Codex process, native session, network or live state: fake backend/IPC only."""
import json
from multiprocessing import AuthenticationError
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from test_worker_host import Fake, TID
from worker_host import Host, atomic, serve_listener


def event(method, turn=None, **params):
    return {'method': method, 'params': {'threadId': TID, **({'turn': turn} if turn else {}), **params}}


class HealthTests(unittest.TestCase):
    def host(self, root):
        backend = []
        def factory(callback):
            backend.append(Fake(callback))
            return backend[0]
        return Host(root, 'Offline health', 'gpt-6.1-sol', 'low', root, factory), backend

    def test_terminal_is_committed_before_the_status_snapshot_and_close_is_persisted(self):
        with tempfile.TemporaryDirectory() as root:
            host, backend = self.host(root)
            try:
                host.event(backend[0], event('turn/started', {'id': 'one'}))
                host.event(backend[0], event('item/completed', item={'type': 'agentMessage', 'phase': 'final_answer'}))
                host.event(backend[0], event('turn/completed', {'id': 'one', 'status': 'completed'}))
                saved = json.loads((Path(root) / 'status.json').read_text('utf-8'))
                terminal = json.loads((Path(root) / 'worker-status.json').read_text('utf-8'))
                self.assertEqual(saved['status'], 'idle')
                self.assertEqual(saved['lifecycle'], terminal)
                self.assertEqual(saved['lifecycle']['state'], 'completed')
                self.assertEqual(saved['lifecycle']['sequence'], 1)
                self.assertTrue(saved['lifecycle']['last_terminal']['final_answer_available'])
            finally:
                host.close()
            saved = json.loads((Path(root) / 'status.json').read_text('utf-8'))
            self.assertEqual(saved['status'], 'closed')
            self.assertTrue(saved['host_closed'])
            self.assertTrue(saved['lifecycle']['host_closed'])
            self.assertTrue(backend[0].closed)

    def test_monitor_failure_is_diagnostic_not_an_exception_into_the_transport_reader(self):
        with tempfile.TemporaryDirectory() as root:
            host, backend = self.host(root)
            try:
                with patch.object(host.monitor, 'observe', side_effect=OSError('PRIVATE-FIXTURE')):
                    host.event(backend[0], event('item/completed'))
                saved = json.loads((Path(root) / 'status.json').read_text('utf-8'))
                self.assertEqual(saved['status'], 'degraded')
                self.assertEqual(saved['health_error'], {'phase': 'lifecycle_event', 'type': 'OSError'})
                self.assertFalse(backend[0].closed)
                self.assertNotIn('PRIVATE-FIXTURE', (Path(root) / 'host-error.json').read_text())
                host.event(backend[0], event('turn/started', {'id': 'recovered'}))
                self.assertEqual(host.snapshot()['status'], 'active')
            finally:
                host.close()

    def test_snapshot_error_does_not_disconnect_the_backend(self):
        with tempfile.TemporaryDirectory() as root:
            host, backend = self.host(root)
            try:
                real_atomic = atomic
                def fail_snapshot(path, value):
                    if path.name == 'status.json':
                        raise OSError('PRIVATE-SNAPSHOT')
                    return real_atomic(path, value)
                with patch('worker_host.atomic', side_effect=fail_snapshot):
                    host.event(backend[0], event('turn/started', {'id': 'one'}))
                self.assertEqual(host.status, 'active')
                self.assertFalse(backend[0].closed)
                host.event(backend[0], event('turn/completed', {'id': 'one', 'status': 'completed'}))
                self.assertEqual(json.loads((Path(root) / 'status.json').read_text())['lifecycle']['state'], 'completed')
                self.assertNotIn('PRIVATE-SNAPSHOT', (Path(root) / 'host-error.json').read_text())
            finally:
                host.close()

    def test_stale_terminal_or_start_cannot_replace_the_current_turn(self):
        with tempfile.TemporaryDirectory() as root:
            host, backend = self.host(root)
            try:
                host.event(backend[0], event('turn/started', {'id': 'one'}))
                host.event(backend[0], event('turn/completed', {'id': 'one', 'status': 'completed'}))
                host.event(backend[0], event('turn/started', {'id': 'two'}))
                host.event(backend[0], event('turn/completed', {'id': 'one', 'status': 'completed'}))
                host.event(backend[0], event('turn/started', {'id': 'one'}))
                self.assertEqual((host.status, host.turn_id), ('active', 'two'))
                host.event(backend[0], event('turn/completed', {'id': 'two'}))
                self.assertEqual((host.status, host.turn_id), ('active', 'two'))
                host.event(backend[0], event('turn/completed', {'id': 'two', 'status': 'completed'}))
                self.assertEqual(host.snapshot()['lifecycle']['sequence'], 2)
            finally:
                host.close()

    def test_close_releases_resources_even_when_monitor_or_connection_cleanup_fails(self):
        with tempfile.TemporaryDirectory() as root:
            host, backend = self.host(root)
            with patch.object(host.monitor, 'close', side_effect=OSError('PRIVATE-CLOSE')), \
                 patch.object(backend[0], 'close', side_effect=OSError('PRIVATE-CONNECTION')):
                host.close()
            self.assertTrue(host.log.closed)
            self.assertTrue(host.lock_file.closed)
            self.assertTrue(host.closed)
            self.assertEqual(json.loads((Path(root) / 'status.json').read_text())['status'], 'closed')
            self.assertNotIn('PRIVATE-', (Path(root) / 'host-error.json').read_text())
            host.monitor.close()

    def test_eof_authentication_and_bad_client_input_do_not_end_the_host(self):
        class Pipe:
            def __init__(self, body): self.body, self.replies = body, []
            def __enter__(self): return self
            def __exit__(self, *_): pass
            def poll(self, _): return True
            def recv_bytes(self, _): return json.dumps(self.body).encode()
            def send_bytes(self, value): self.replies.append(json.loads(value))
        class Listener:
            def __init__(self, rows): self.rows = iter(rows)
            def accept(self):
                value = next(self.rows)
                if isinstance(value, BaseException): raise value
                return value
        with tempfile.TemporaryDirectory() as root:
            host, backend = self.host(root)
            status, stop = Pipe({'command': 'status'}), Pipe({'command': 'stop'})
            try:
                serve_listener(host, Listener([EOFError(), AuthenticationError('PRIVATE-AUTH'),
                    Pipe({'command': 'send'}), status, stop]))
                self.assertEqual(status.replies[0]['status'], 'idle')
                self.assertEqual(stop.replies[0]['lifecycle']['hold'], 'stop')
                self.assertEqual(json.loads((Path(root) / 'status.json').read_text())['lifecycle']['hold'], 'stop')
                self.assertFalse(backend[0].closed)
                self.assertNotIn('PRIVATE-AUTH', (Path(root) / 'host-error.json').read_text())
            finally:
                host.close()

    def test_atomic_snapshot_retries_windows_sharing_and_preserves_old_file_on_failure(self):
        with tempfile.TemporaryDirectory() as root:
            target = Path(root) / 'status.json'
            atomic(target, {'value': 'old'})
            original = Path.replace
            calls = []
            def sharing(path, destination):
                calls.append(path)
                if len(calls) == 1:
                    error = PermissionError('PRIVATE-LOCK')
                    error.winerror = 32
                    raise error
                return original(path, destination)
            with patch.object(Path, 'replace', sharing):
                atomic(target, {'value': 'new'})
            self.assertEqual(len(calls), 2)
            self.assertEqual(json.loads(target.read_text()), {'value': 'new'})
            with patch.object(Path, 'replace', side_effect=OSError('PRIVATE-PERMANENT')):
                with self.assertRaises(OSError): atomic(target, {'value': 'lost'})
            self.assertEqual(json.loads(target.read_text()), {'value': 'new'})
            self.assertEqual(list(Path(root).glob('*.tmp')), [])


if __name__ == '__main__':
    unittest.main()
