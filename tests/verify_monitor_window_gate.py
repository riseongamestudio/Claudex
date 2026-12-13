"""Native instance arbitration without creating a window or a WebView process."""
import importlib.util
from importlib.machinery import SourceFileLoader
from pathlib import Path
import sys
import threading
import tempfile
import uuid
from multiprocessing.connection import Client
import json
import subprocess
import time

root=Path(__file__).resolve().parents[1]/'app'
loader=SourceFileLoader('monitor_launcher_test',str(root/'launcher.pyw'))
spec=importlib.util.spec_from_loader(loader.name,loader)
m=importlib.util.module_from_spec(spec)
# Native mutex/pipe behavior stays real, but tests never address a running user app.
source=loader.get_source(loader.name)
assert source.count('Cockdex.NativeWindow') == 4, 'Launcher and quit IPC names must all be isolated from the live app'
identity='CockdexTest.'+uuid.uuid4().hex
source=source.replace('Cockdex.NativeWindow',identity)
exec(compile(source,str(root/'launcher.pyw'),'exec'),m.__dict__)
temporary=tempfile.TemporaryDirectory(prefix='cockdex-window-gate-')
m.APP_DATA=Path(temporary.name)
m.APP_DATA.mkdir(parents=True,exist_ok=True)
opened=threading.Event()
targets=[]
def activate(url):
    targets.append(url)
    opened.set()
quit_requests=[]
def quit_action(reply):
    quit_requests.append(True)
    reply.put({'status':'busy'})
first=m.WindowGate(activate, quit_action=quit_action)
try:
    assert first.primary
    sys.argv=['launcher.pyw','--background']
    hidden=m.WindowGate(lambda _: None, activate_window=False)
    try:
        assert not hidden.primary
        assert not opened.wait(.15) and not targets, 'Background handoff unexpectedly opened a window'
    finally:hidden.close()
    sys.argv=['launcher.pyw','cockdex://request?thread=00000000-0000-0000-0000-000000000001&request=test']
    second=m.WindowGate(lambda _: None)
    try:
        assert not second.primary
        assert opened.wait(3)
        assert 'control=' in targets[0] and '&request=test' in targets[0]
    finally:second.close()
    with Client('\\\\.\\pipe\\'+identity, family='AF_PIPE', authkey=(m.APP_DATA/'window-ipc.key').read_bytes()) as client:
        client.send({'command':'quit','version':1})
        assert client.poll(3)
        assert client.recv()=={'status':'busy'}
    assert quit_requests==[True] and len(targets)==1, 'Quit must reach shutdown callback without activating a window'
finally:
    first.close()
    temporary.cleanup()
print('PASS background handoff stays hidden; explicit second launch activates the original window and routes request; no second renderer.')

# Real isolated owner process: --quit must wait past its acknowledgement until
# renderer/tray cleanup, gate release and process exit, not merely hide a card.
with tempfile.TemporaryDirectory(prefix='cockdex-quit-owner-') as directory:
    folder=Path(directory)
    isolated=folder/'isolated_launcher.pyw'
    # The first fixture's daemon accept may still own its unique pipe handle.
    owner_source=source.replace(identity,'CockdexTest.'+uuid.uuid4().hex)
    isolated.write_text(owner_source, encoding='utf-8')
    m=importlib.util.module_from_spec(spec)
    exec(compile(owner_source,str(root/'launcher.pyw'),'exec'),m.__dict__)
    worker=folder/'owner.py'
    worker.write_text('''import importlib.util,json,sys
from importlib.machinery import SourceFileLoader
from pathlib import Path
from queue import Queue
from types import SimpleNamespace
sys.path.insert(0, ROOT)
loader=SourceFileLoader('isolated_owner', ISOLATED)
m=importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name,loader))
loader.exec_module(m)
m.APP_DATA=Path(FOLDER)
events=[]
class Tray:
    def __init__(self,*args):pass
    def start(self):return True
    def hide_icon(self):events.append('icon hidden')
    def close(self):events.append('tray closed')
    def restore_icon(self):events.append('icon restored')
class Renderer:
    process=None
    def poll_shown(self):return False
    def close(self):events.append('renderer closed')
    def suspend_for_exit(self):pass
    def restore_after_exit(self):pass
sys.modules['desktop']=SimpleNamespace(NativeTray=Tray,native_window=lambda *a:None)
m.DesktopWindow=Renderer
m.exit_cockpit=lambda **kwargs:kwargs['result'].update(backend_absent=True) or events.append('backend shutdown') or True
m.desktop_pet=lambda *a,**k:None
actions=Queue()
gate=m.WindowGate(lambda url:events.append('unexpected show'),quit_action=lambda reply:actions.put(('quit',reply)))
Path(READY).touch()
try:m.run_desktop(actions,m.URL,True)
finally:
    gate.close()
    events.append('gate closed')
    Path(REPORT).write_text(json.dumps(events))
'''.replace('ROOT',repr(str(root))).replace('ISOLATED',repr(str(isolated)))
          .replace('FOLDER',repr(str(folder))).replace('READY',repr(str(folder/'ready')))
          .replace('REPORT',repr(str(folder/'report.json'))),encoding='utf-8')
    with (folder/'worker.log').open('w') as log:
        owner=subprocess.Popen([sys.executable,str(worker)],stdout=log,stderr=log,
                               creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            deadline=time.monotonic()+8
            while not (folder/'ready').exists() and owner.poll() is None and time.monotonic()<deadline:
                time.sleep(.03)
            assert (folder/'ready').exists(), 'Isolated owner failed to start: '+(folder/'worker.log').read_text()
            m.APP_DATA=folder
            m.listening=lambda:False
            assert m.quit_existing(timeout=8)==0, 'Owner exit was not confirmed'
            assert owner.wait(timeout=2)==0
            assert json.loads((folder/'report.json').read_text())==[
                'icon hidden','backend shutdown','renderer closed','tray closed','gate closed']
        finally:
            if owner.poll() is None:
                owner.terminate()  # Only this uniquely isolated test child.
                owner.wait(timeout=3)
print('PASS isolated real owner lifecycle: authenticated quit, immediate icon hide, backend request, renderer/tray/gate cleanup, confirmed process exit')
