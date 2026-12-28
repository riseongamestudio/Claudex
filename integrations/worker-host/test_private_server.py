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
