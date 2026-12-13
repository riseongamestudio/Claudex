"""Isolated registry and real inherited-stdout fixtures; no live Desktop/jobs."""
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
from unittest.mock import patch

ROOT=Path(__file__).resolve().parents[1];sys.path.insert(0,str(ROOT/'app'))
import desktop_relay as relay

with tempfile.TemporaryDirectory(prefix='relay-engine-exit-') as temporary:
    root=Path(temporary);registry=root/'active.json'
    old={'schemaVersion':1,'pid':101,'enginePid':102,'epoch':'old'}
    new={'schemaVersion':1,'pid':201,'enginePid':202,'epoch':'new'}
    registry.write_text(json.dumps(old))
    with patch.object(relay,'process_alive',side_effect=lambda pid:pid!=102):
        relay.publish_registry(registry,new)
    assert json.loads(registry.read_text())==new
    assert not relay.release_registry(registry,old),'Delayed old cleanup erased new owner'
    for engine_status in (True,None):
        registry.write_text(json.dumps(old));before=registry.read_bytes()
        with patch.object(relay,'process_alive',side_effect=lambda pid:True if pid==101 else engine_status):
            try:relay.publish_registry(registry,new)
            except relay.RegistryConflictError:pass
            else:raise AssertionError('Live/unknown native owner was displaced')
        assert registry.read_bytes()==before
    for altered in [dict(old,enginePid=None),dict(old,enginePid='102'),dict(old,enginePid=2**40),dict(old,epoch='')]:
        registry.write_text(json.dumps(altered));before=registry.read_bytes()
        with patch.object(relay,'process_alive',return_value=False):
            try:relay.publish_registry(registry,new)
            except relay.RegistryConflictError:pass
            else:raise AssertionError('Malformed owner was displaced')
        assert registry.read_bytes()==before
    registry.write_text(json.dumps(old));barrier=threading.Barrier(2);winners=[];errors=[]
    def claim(value):
        barrier.wait()
        try:relay.publish_registry(registry,value);winners.append(value)
        except relay.RegistryConflictError:errors.append(True)
    other=dict(new,pid=301,enginePid=302,epoch='other')
    with patch.object(relay,'process_alive',side_effect=lambda pid:pid!=102):
        workers=[threading.Thread(target=claim,args=(value,)) for value in (new,other)]
        for thread in workers:thread.start()
        for thread in workers:thread.join(3);assert not thread.is_alive()
    assert len(winners)==len(errors)==1 and json.loads(registry.read_text())==winners[0]
    assert not relay.release_registry(registry,old)
    assert relay.release_registry(registry,winners[0])

    class HeldInput:
        def __init__(self):self.release=threading.Event()
        def read(self,*args):self.release.wait(7);return b''
    holder_pid=root/'holder.pid';holder_done=root/'holder.done'
    holder=root/'holder.py'
    holder.write_text('import os,time,sys\nfrom pathlib import Path\n'
        'Path(sys.argv[1]).write_text(str(os.getpid()))\ntime.sleep(4)\nPath(sys.argv[2]).touch()\n')
    engine=root/'engine.py'
    engine.write_text('import subprocess,sys,time\n'
        'subprocess.Popen([sys.executable,sys.argv[1],sys.argv[2],sys.argv[3]],'
        'stdin=subprocess.DEVNULL,stdout=sys.stdout,stderr=subprocess.DEVNULL,close_fds=False)\n'
        'time.sleep(.15)\nsys.stdout.buffer.write(b"final-native-output\\n");sys.stdout.buffer.flush()\n')
    held=HeldInput();output=io.BytesIO();started=time.monotonic()
    try:
        code=relay.run_relay([sys.executable,str(engine),str(holder),str(holder_pid),str(holder_done)],
                             registry,stdin=held,stdout=output)
        elapsed=time.monotonic()-started
        assert code==0 and elapsed<3,(code,elapsed)
        assert output.getvalue()==b'final-native-output\n' and not registry.exists()
        assert holder_pid.exists() and relay.process_alive(int(holder_pid.read_text()))
        assert not holder_done.exists(),'Holder ended before blocked-EOF lifetime was exercised'
    finally:
        held.release.set()
    deadline=time.monotonic()+6
    while not holder_done.exists() and time.monotonic()<deadline:time.sleep(.05)
    assert holder_done.exists(),'Owned holder did not exit naturally'
print('PASS native engine lifetime: OS-proven dead engine retires stale wrapper registry; '
      'active/unknown/malformed owners protected; concurrent claim exactly one winner; '
      'epoch cleanup preserves successor; inherited stdout holder remains alive while '
      'relay returns under3s with final output and no registry, holder exits naturally')
