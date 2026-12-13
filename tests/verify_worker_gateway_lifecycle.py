"""Actual isolated HTTP/WAL draining; no live owner, process signal or native model."""
from concurrent.futures import ThreadPoolExecutor
import contextlib
import http.client
import importlib.util
import io
import json
from pathlib import Path
import secrets
import sys
import tempfile
import threading
import uuid
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1];sys.path.insert(0, str(ROOT / 'app'))
from worker_gateway import WorkerGateway, GatewayHTTP, GatewayError, call_gateway, private_json
from worker_events import WorkerEvents
def uid():return str(uuid.uuid4())
def reject(call, code):
    try:call()
    except GatewayError as error:assert error.code == code, (error.code, code)
    else:raise AssertionError('Expected scoped lifecycle rejection')
class Native:
    def __init__(self):self.entered=threading.Event();self.release=threading.Event();self.frames=[]
    def features(self):return {'alive':True,'worker_events':True,'worker_events_protocol':1,'worker_tool_output':True,'epoch':'fixture-epoch'}
    def target(self, target):
        return {'ready': True, 'main_thread_id': target, 'epoch': 'fixture-epoch',
                'model_provider_id': 'fixture-provider', 'provider_history': {
                    'protocol': 1, 'provider_id': 'fixture-provider', 'route_kind': 'other',
                    'evidence': 'native_thread_effective_provider'}}
    def worker_event(self, request):
        self.frames.append(request);self.entered.set();assert self.release.wait(5)
        return {**{key:request[key] for key in ('epoch','event_id','worker_thread_id','main_thread_id')},
                'accepted':True,'transport':'desktop-tool-output','native_method':'turn/start','turn_id':'fixture-turn'}

with tempfile.TemporaryDirectory(prefix='cockdex-gateway-lifecycle-') as temporary:
    home=Path(temporary);database=home/'events.sqlite';store=WorkerEvents(database);native=Native()
    worker,main,registration=uid(),uid(),uid();secret=secrets.token_urlsafe(32)
    store.register_worker(worker,main,'Fixture worker',registration_id=registration,credential=secret)
    gateway=WorkerGateway(store,native,home,home/'active.json');server=GatewayHTTP(gateway)
    thread=threading.Thread(target=server.serve_forever,kwargs={'poll_interval':.01});thread.start()
    admin={**server.descriptor(),'credential':server.admin_token}
    identity={key:admin[key] for key in ('protocol','pid','owner_id')}
    def status(credential=server.admin_token):return call_gateway(admin,'/v1/admin/status',credential=credential)
    try:
        initial=status();assert initial['ready'] and initial['in_flight_dispatches']==0 and not native.frames
        assert not any(key in json.dumps(initial) for key in ('credential','token','text','payload','result'))
        reject(lambda:status(secret),'supervisor_credential_required')
        reject(lambda:status('x'*43),'supervisor_credential_required')
        reject(lambda:call_gateway(admin,'/v1/admin/shutdown',body={**identity,'owner_id':uid()},credential=server.admin_token),'gateway_owner_mismatch')
        reject(lambda:call_gateway(admin,'/v1/admin/shutdown',body=identity,credential=secret),'supervisor_credential_required')
        connection=http.client.HTTPConnection('127.0.0.1',server.server_address[1])
        connection.request('GET','/v1/admin/status',headers={'Authorization':'Bearer '+server.admin_token,'Origin':'https://cross-site.example'})
        response=connection.getresponse();assert response.status==403;response.read();connection.close()
        connection=http.client.HTTPConnection('127.0.0.1',server.server_address[1])
        connection.request('POST','/v1/admin/shutdown',json.dumps(identity),headers={
            'Authorization':'Bearer '+server.admin_token,'Content-Type':'application/json','Origin':'https://cross-site.example'})
        response=connection.getresponse();assert response.status==403;response.read();connection.close()
        assert status()['accepting_events'], 'Rejected shutdown cannot change admission'
        event={'event_id':uid(),'kind':'completed','text':'Private actual fixture result'}
        with ThreadPoolExecutor(2) as pool:
            pending=pool.submit(call_gateway,admin,'/v1/events',body=event,registration=registration,credential=secret)
            assert native.entered.wait(2)
            assert status()['in_flight_dispatches']==1
            accepted=call_gateway(admin,'/v1/admin/shutdown',body=identity,credential=server.admin_token)
            assert accepted['shutdown_accepted'] and accepted['process_exit_verified'] is False
            draining=status();assert draining['state']=='draining' and not draining['accepting_events'] and thread.is_alive()
            reject(lambda:call_gateway(admin,'/v1/events',body={'event_id':uid(),'kind':'failed','text':'No new event'},registration=registration,credential=secret),'gateway_draining')
            queued_id=uid()
            store.enqueue(registration,secret,queued_id,'blocked','Durable queued fixture')
            gateway.drain()
            assert len(native.frames)==1 and store.receipt(registration,secret,queued_id)['state']=='queued'
            # Receipt reads stay authorized while the existing native attempt drains.
            read=call_gateway(admin,'/v1/events/'+event['event_id'],registration=registration,credential=secret)
            assert read['state']=='submitted'
            native.release.set();receipt=pending.result(3);assert receipt['state']=='accepted'
        thread.join(3);assert not thread.is_alive();server.server_close()
        assert len(native.frames)==1
        store.close()
        with WorkerEvents(database) as recovered:
            assert recovered.receipt(registration,secret,event['event_id'])==receipt
            assert recovered.enqueue(registration,secret,event['event_id'],'completed',event['text'])==receipt
            assert recovered.receipt(registration,secret,queued_id)['state']=='queued'
        # CLI is mocked only at the OS-read boundary; it must never delete an
        # owner descriptor or confuse admission with verified process exit.
        spec=importlib.util.spec_from_file_location('lifecycle_cli',ROOT/'scripts/cockdex-worker.py')
        cli=importlib.util.module_from_spec(spec);spec.loader.exec_module(cli)
        private_json(home/'supervisor.json',admin)
        descriptor=(home/'supervisor.json').read_bytes()
        for alive,verified in [(True,False),(False,True)]:
            with patch.object(cli,'call_gateway',side_effect=[initial,accepted]),patch('desktop_relay.process_alive',return_value=alive),contextlib.redirect_stdout(io.StringIO()) as output:
                assert cli.main(['--state-dir',str(home),'shutdown','--wait-seconds','0'])==0
            value=json.loads(output.getvalue());assert value['shutdown_accepted'] and value['process_exit_verified'] is verified
            assert (home/'supervisor.json').read_bytes()==descriptor
    finally:
        native.release.set()
        if thread.is_alive():server.shutdown();thread.join(3)
        server.server_close();store.close()
print('PASS gateway lifecycle: admin identity/status, worker/wrong-auth/cross-origin denied, no native status send, busy dispatch drains, new admission rejected, same WAL accepted/dedup retained and CLI acceptance/exit distinction without deletion/signals')
