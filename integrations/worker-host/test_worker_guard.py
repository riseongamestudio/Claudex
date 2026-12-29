"""Offline guard checks. Never contacts a daemon or starts Codex/thread/tools."""
import json
from pathlib import Path
import os
import tempfile
import unittest
from unittest.mock import patch
import sys
import transport

from worker_guard import clean_environment, thread_environment_config, validate_memory_limit
from worker_host import Host


class GuardTests(unittest.TestCase):
    def test_secret_names_case_insensitive_and_parent_is_untouched(self):
        environment = {'PATH': 'tools', 'CODEX_HOME': 'home', 'SystemRoot': 'windows',
                       'OPENAI_API_KEY': 'sample-one', 'TokenValue': 'sample-two',
                       'WiFi_Password': 'sample-three', 'aws_credentials': 'sample-four',
                       'client_secret': 'sample-five', 'MONKEY': 'sample-six'}
        before = environment.copy()
        safe = clean_environment(environment)
        self.assertEqual(safe, {'PATH': 'tools', 'CODEX_HOME': 'home', 'SystemRoot': 'windows'})
        self.assertEqual(environment, before)
        policy = thread_environment_config(environment)
        shell = policy['shell_environment_policy']
        self.assertEqual(shell['inherit'], 'none')
        self.assertEqual(shell['set'], safe)
        self.assertEqual(set(shell['include_only']), set(safe))
        self.assertFalse(policy['allow_login_shell'])
        self.assertFalse(shell['ignore_default_excludes'])
        self.assertNotIn('sample-one', json.dumps(policy))
        self.assertNotIn('KEY', ''.join(shell['include_only']))

    def test_empty_environment_does_not_disable_the_final_allowlist(self):
        policy = thread_environment_config({})['shell_environment_policy']
        self.assertTrue(policy['include_only'])
        self.assertEqual(policy['set'], {})

    def test_requested_memory_cap_refuses_unverified_proxy_before_initialize(self):
        with tempfile.TemporaryDirectory() as root:
            target = Path(root) / 'private'
            class FakeProxy:
                def rpc(self, *_): self.fail('must not initialize a proxy as a capped worker')
                def close(self): pass
            def factory(_):
                return FakeProxy()
            with self.assertRaisesRegex(RuntimeError, 'not verified'):
                Host(target, 'Guard test', 'gpt-6.1-sol', 'high', root, factory,
                     process_memory_bytes=24 << 30)
        for value in (True, 0, -1, '24GiB'):
            with self.assertRaises(ValueError):
                validate_memory_limit(value)

    def test_private_policy_does_not_copy_environment_values_into_thread_config(self):
        config = thread_environment_config({'PATH': 'private-tools', 'KEY': 'sample-secret'}, include_values=False)
        policy = config['shell_environment_policy']
        self.assertEqual(policy['inherit'], 'all')
        self.assertEqual(policy['set'], {})
        self.assertEqual(policy['include_only'], ['PATH'])
        self.assertNotIn('private-tools', json.dumps(config))

    def test_proxy_spawn_is_scrubbed_before_child_creation(self):
        observed = {}
        def fake_spawn(_argv, **options):
            observed.update(options)
            raise OSError('fixture stops before process creation')
        with tempfile.TemporaryDirectory() as root, patch.dict(os.environ, {'TOKEN': 'sample-secret', 'PATH': 'tools'}, clear=True), patch.object(transport.subprocess, 'Popen', fake_spawn):
            with self.assertRaises(transport.ControlError):
                transport.DaemonProxy(sys.executable, lambda *_: None, root)
        self.assertEqual(observed['env'], {'PATH': 'tools'})

    def test_thread_override_not_global_config_and_proxy_receives_no_secrets(self):
        class Fake:
            def __init__(self): self.calls = []
            def rpc(self, method, params):
                self.calls.append((method, params))
                if method == 'model/list': return {'data':[{'model':'gpt-6.1-sol','supportedReasoningEfforts':[{'reasoningEffort':'high'}, {'reasoningEffort':'low'}]}]}
                if method == 'thread/start': return {'thread': {'id': '00000000-0000-4000-8000-000000000001'}}
                return {}
            def send(self, _): pass
            def close(self): pass
        fake = Fake()
        with tempfile.TemporaryDirectory() as root, patch.dict(os.environ, {'USER_TOKEN': 'sample-hidden', 'PATH': 'tools'}, clear=True):
            host = Host(root, 'Guard test', 'gpt-6.1-sol', 'high', root, lambda _: fake)
            host.close()
        start = next(params for method, params in fake.calls if method == 'thread/start')
        self.assertEqual(start['config']['shell_environment_policy']['set'], {'PATH': 'tools'})
        self.assertFalse(any(method.startswith('config/') or method.startswith('command/') for method, _ in fake.calls))
        self.assertNotIn('sample-hidden', json.dumps(fake.calls))

    def test_private_relaunch_keeps_adoption_and_guard_without_copying_environment_values(self):
        identity='00000000-0000-4000-8000-000000000051'
        class FakePrivate:
            memory_guard_verified=True
            process_memory_bytes=24<<30
            def __init__(self): self.calls=[]
            def rpc(self,method,params):
                self.calls.append((method,params))
                if method=='thread/read': return {'thread':{'id':identity,'status':{'type':'notLoaded'}}}
                if method=='thread/resume': return {'thread':{'id':identity},'model':'gpt-6.1-sol','reasoningEffort':'high'}
                return {}
            def send(self,_): pass
            def close(self): pass
        with tempfile.TemporaryDirectory() as root, patch.dict(os.environ, CODEX_HOME=root):
            path=Path(root)
            (path/'sessions').mkdir()
            (path/'sessions'/('rollout-test-'+identity+'.jsonl')).write_text(json.dumps({
                'type':'session_meta','payload':{'id':identity,'source':'exec','originator':'codex_exec'}})+'\n')
            adoption={'status':'adopted','thread_id':identity,'handoff_id':'fixture'}
            (path/'status.json').write_text(json.dumps({'thread_id':identity,'execution_route':'private'}))
            (path/'lifecycle.json').write_text(json.dumps(adoption))
            for _ in range(2):
                fake=FakePrivate()
                host=Host(root,'Guard test','gpt-6.1-sol','high',root,lambda _:fake,
                          claim_unowned=True,process_memory_bytes=24<<30)
                host.close()
                self.assertEqual(json.loads((path/'lifecycle.json').read_text()),adoption)
                resume=next(params for method,params in fake.calls if method=='thread/resume')
                self.assertEqual(resume['config']['shell_environment_policy']['set'],{})
            with self.assertRaisesRegex(RuntimeError,'no daemon fallback'):
                Host(root,'Guard test','gpt-6.1-sol','high',root,lambda _:self.fail('must not open daemon'),claim_unowned=True)


if __name__ == '__main__':
    unittest.main()
