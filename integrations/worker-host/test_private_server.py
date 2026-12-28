"""Synthetic Python child only: no Codex daemon/thread, no AI/model calls."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import private_server
from private_server import PrivateServer


@unittest.skipUnless(os.name == 'nt', 'Windows Job Objects')
class PrivateServerTests(unittest.TestCase):
    def test_large_history_does_not_disconnect_worker_or_lose_completion(self):
        import io, json, queue, threading
        from types import SimpleNamespace
        server = object.__new__(PrivateServer)
        complete = {'method': 'turn/completed', 'params': {'turn': {'status': 'completed'}}}
        wire = (b'{"id":"history","result":{"text":"' + b'x' * (private_server.MAX_MESSAGE + 70000)
                + b'"}}\n{"id":"other","result":{}}\n' + json.dumps(complete).encode() + b'\n')
        server.process = SimpleNamespace(stdout=io.BytesIO(wire), poll=lambda: None)
        server.closed, server.lock = False, threading.Lock()
        server.waiters = {key: queue.Queue(1) for key in ['history', 'other']}
        seen = []
        server.callback = lambda _, event: seen.append(event)
        server._read()
        self.assertEqual(server.waiters['history'].get_nowait()['error']['code'], -32098)
        self.assertEqual(seen[0], {'method': '_oversized', 'params': {'bytes': wire.index(b'\n') + 1}})
        self.assertEqual(seen[1], complete)
        self.assertEqual(seen[2]['method'], '_disconnected')  # EOF only
        self.assertEqual(seen[2]['params']['reason'], 'eof')
        self.assertTrue(seen[2]['params']['engine_alive'])

    def test_job_blocks_large_allocation_and_children_inherit_limit(self):
        fixture = '''import json,sys,subprocess
for line in sys.stdin.buffer:
 r=json.loads(line)
 if r.get('method')=='allocate':
  try: x=bytearray(512*1024*1024); result={'limited':False}
  except MemoryError: result={'limited':True}
 elif r.get('method')=='child':
  p=subprocess.run([sys.executable,'-c',"try: x=bytearray(512*1024*1024); print('uncapped')\\nexcept MemoryError: print('limited')"],capture_output=True,text=True)
  result={'child':p.stdout.strip()}
 else: result={'ok':True}
 print(json.dumps({'id':r['id'],'result':result}),flush=True)
'''
        with tempfile.TemporaryDirectory() as root:
            script=Path(root)/'fixture.py'
            script.write_text(fixture,encoding='utf-8')
            real_spawn=subprocess.Popen
            def spawn(argv,**options):
                self.assertEqual(argv,[sys.executable,'app-server'])
                self.assertNotIn('SAMPLE_TOKEN',options['env'])
                return real_spawn([sys.executable,'-u',str(script)],**options)
            with patch.dict(os.environ,{'SAMPLE_TOKEN':'sample-secret'}), patch.object(private_server.subprocess,'Popen',spawn):
                server=PrivateServer(sys.executable,lambda *_:None,root,256<<20)
            try:
                self.assertTrue(server.memory_guard_verified)
                self.assertEqual(server.rpc('initialize',{}),{'ok':True})
                self.assertEqual(server.rpc('allocate',{}),{'limited':True})
                self.assertEqual(server.rpc('child',{}),{'child':'limited'})
            finally:
                server.close()
            self.assertIsNotNone(server.process.poll())


if __name__ == '__main__':
    unittest.main()
