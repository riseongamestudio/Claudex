"""Owner-bound diagnostics only; no live registry/helper/Desktop modifications."""
import json
import io
import os
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'app'))
import desktop_relay as relay

with tempfile.TemporaryDirectory(prefix='cockdex-status-owner-') as folder:
    root=Path(folder)
    registry=root/'active.json'
    status=root/'runtime-status.json'
    owner={'schemaVersion':1,'pid':11,'enginePid':12,'epoch':'owner-a'}
    active={'version':1,'pid':11,'enginePid':12,'epoch':'owner-a','state':'active'}
    probe={'version':1,'pid':21,'enginePid':22,'epoch':'probe','state':'incompatible'}
    registry.write_text(json.dumps(owner),encoding='utf-8')
    with patch.object(relay,'process_alive',return_value=True):
        assert relay.publish_runtime_status(registry,active)
        original=status.read_bytes()
        assert not relay.publish_runtime_status(registry,probe)
        assert status.read_bytes()==original,'Live owner diagnostics overwritten by auxiliary'
        for altered in ({'enginePid':99},{'epoch':'another-epoch'}):
            assert not relay.publish_runtime_status(registry,{**active,**altered})
        assert json.loads(registry.read_text())==owner,'Diagnostic writer changed active registry'
        adapter=relay.RelayAdapter(registry)
        adapter.configured_plan=root/'review.json'
        adapter.configured_plan.write_text('{}')
        # Old helpers may already have written a conflicting singleton status.
        status.write_text(json.dumps(probe),encoding='utf-8')
        with patch.object(relay,'load_plan',return_value={}):
            assert adapter.readiness()['code']=='desktop_reload_required','Reader trusted another live process failure'
            status.write_text(json.dumps({**active,'state':'incompatible'}),encoding='utf-8')
            assert adapter.readiness()['code']=='desktop_protocol_incompatible'
        registry.unlink()
        assert not relay.publish_runtime_status(registry,probe),'Another live failed launch status must be preserved'
    with patch.object(relay,'process_alive',return_value=False):
        assert relay.publish_runtime_status(registry,probe),'Dead diagnostics should not block the next launch'
    registry.write_text('not-json',encoding='utf-8')
    original=status.read_bytes()
    assert not relay.publish_runtime_status(registry,active)
    assert status.read_bytes()==original
    assert not list(root.glob('runtime-*.tmp'))

with tempfile.TemporaryDirectory(prefix='cockdex-status-passthrough-') as folder:
    root=Path(folder);registry=root/'active.json';status=root/'runtime-status.json'
    owner={'schemaVersion':1,'pid':os.getpid(),'enginePid':777,'epoch':'owned-fixture'}
    registry.write_text(json.dumps(owner),encoding='utf-8')
    status.write_text(json.dumps({**owner,'version':1,'state':'active'}),encoding='utf-8')
    before=status.read_bytes()
    raw=b'{"id":1,"method":"fixture/passthrough"}\n';out=io.BytesIO()
    command=[sys.executable,'-c','import sys;sys.stdout.buffer.write(sys.stdin.buffer.read())']
    # This fixture represents an active native owner. A fabricated dead engine
    # PID now correctly allows stale-owner recovery, so state liveness explicitly.
    with patch.object(sys,'frozen',True,create=True), patch.object(relay,'process_alive',return_value=True):
        assert relay.run_relay(command,registry,stdin=io.BytesIO(raw),stdout=out)==0
    assert out.getvalue()==raw,'Owner collision must retain exact native child passthrough'
    assert status.read_bytes()==before,'Frozen owner-collision fallback replaced working owner status'
    assert json.loads(registry.read_text())==owner
    own_status=json.loads((root/('instance-'+str(os.getpid())+'.json')).read_text())
    assert own_status['state']=='registration_conflict'
    assert set(own_status)=={'version','pid','enginePid','epoch','state','at'}
print('PASS owner-bound runtime diagnostics: live owner/probe isolation, engine+epoch match, old singleton reader rejection, failed/dead owner handling, malformed registry and temp cleanup')
