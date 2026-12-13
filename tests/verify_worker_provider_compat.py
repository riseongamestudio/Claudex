"""Synthetic provider evidence and an actual temporary private WAL; no live owner."""
from pathlib import Path
import secrets
import sys
import tempfile
import threading
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from worker_events import WorkerEvents
from worker_provider_compat import assess, CompatibilityReceipts
from worker_gateway import WorkerGateway, GatewayHTTP, call_gateway


def uid():
    return str(uuid.uuid4())


def target(main, epoch='synthetic-epoch', kind='cockpit_codex_local_access'):
    return {'ready': True, 'main_thread_id': main, 'epoch': epoch,
            'model_provider_id': 'synthetic-per-thread-provider',
            'provider_history': {'protocol': 1, 'provider_id': 'synthetic-per-thread-provider',
                'route_kind': kind, 'evidence': 'authenticated_provider_connection'}}


main = uid()
evidence = target(main)
assert assess(evidence, main, 'synthetic-epoch') == {
    'allowed': False, 'reason': 'provider_history_incompatible'}
assert assess({'ready': True, 'main_thread_id': main, 'epoch': 'synthetic-epoch'}, main,
              'synthetic-epoch')['reason'] == 'provider_history_preflight_unavailable'
for changed in [dict(evidence, epoch='old-epoch'), dict(evidence, main_thread_id=uid()),
                dict(evidence, model_provider_id='different-thread-provider')]:
    assert assess(changed, main, 'synthetic-epoch')['reason'] == 'provider_history_preflight_unavailable'

other = target(main, kind='other')
other['provider_history']['evidence'] = 'native_thread_effective_provider'
assert assess(other, main, 'synthetic-epoch')['allowed']

compatible = target(main)
compatible['provider_history'].update(evidence='authenticated_provider_capability', capabilities={
    'protocol': 1, 'account_rebuild': True, 'standalone_host_results': ['cockdex.worker_event']})
assert assess(compatible, main, 'synthetic-epoch') == {'allowed': True, 'reason': None}
for key, value in [('protocol', True), ('account_rebuild', 'true'),
                   ('standalone_host_results', ['codex_app.send_message_to_thread']),
                   ('standalone_host_results', [{'name': 'cockdex.worker_event'}])]:
    malformed = target(main)
    malformed['provider_history'] = {**compatible['provider_history'],
        'capabilities': {**compatible['provider_history']['capabilities'], key: value}}
    assert not assess(malformed, main, 'synthetic-epoch')['allowed']

with tempfile.TemporaryDirectory(prefix='cockdex-provider-compat-') as temporary:
    path = Path(temporary) / 'events.sqlite'
    worker, registration, event = uid(), uid(), uid()
    credential = secrets.token_urlsafe(32)
    with WorkerEvents(path) as store:
        store.register_worker(worker, main, 'Synthetic worker', registration_id=registration,
                              credential=credential)
        queued = store.enqueue(registration, credential, event, 'completed', 'Synthetic private result')
        compatibility = CompatibilityReceipts(path)
        compatibility.hold(event, 'provider_history_incompatible')
        receipt = compatibility.decorate(store.receipt(registration, credential, event))
        assert receipt['state'] == 'queued' and receipt['reason'] == 'provider_history_incompatible'
        assert receipt['no_dispatch'] is True and 'owner_epoch' not in receipt
        assert store.receipt(registration, credential, event) == queued, 'Event state/receipt contract stays unchanged'
    with WorkerEvents(path) as store:
        compatibility = CompatibilityReceipts(path)
        same = store.enqueue(registration, credential, event, 'completed', 'Synthetic private result')
        assert same['payload_hash'] == queued['payload_hash'] and same['state'] == 'queued'
        assert compatibility.decorate(same)['reason'] == 'provider_history_incompatible'
        compatibility.clear(event)
        assert compatibility.decorate(same) == same
        features = {'alive': True, 'worker_events': True, 'worker_tool_output': True,
                    'worker_events_protocol': 1, 'epoch': 'synthetic-epoch'}
        claimed = store.claim_event(event, features)
        assert claimed['claimed'] and claimed['event']['payload_hash'] == queued['payload_hash']
        accepted = store.settle(event, 'synthetic-epoch', 'accepted', receipt={'turn_id': 'synthetic-turn'})
        compatibility.hold(event, 'provider_history_incompatible')
        assert compatibility.decorate(accepted) == accepted
        assert store.claim_event(event, features)['claimed'] is False


class Native:
    def __init__(self, main):
        self.main, self.evidence, self.frames = main, target(main), []
    def features(self):
        return {'alive': True, 'worker_events': True, 'worker_tool_output': True,
                'worker_events_protocol': 1, 'epoch': 'synthetic-epoch'}
    def target(self, main):
        assert main == self.main
        return self.evidence
    def worker_event(self, request):
        self.frames.append(request)
        return {**{key: request[key] for key in ('epoch', 'event_id', 'worker_thread_id', 'main_thread_id')},
                'accepted': True, 'native_method': 'turn/start', 'transport': 'desktop-tool-output',
                'turn_id': 'synthetic-turn'}


with tempfile.TemporaryDirectory(prefix='cockdex-provider-http-') as temporary:
    home = Path(temporary)
    worker, main, registration, event = uid(), uid(), uid(), uid()
    credential = secrets.token_urlsafe(32)
    native = Native(main)
    with WorkerEvents(home / 'events.sqlite') as store:
        store.register_worker(worker, main, 'Synthetic worker', registration_id=registration,
                              credential=credential)
        gateway = WorkerGateway(store, native, home, home / 'active.json')
        server = GatewayHTTP(gateway)
        thread = threading.Thread(target=server.serve_forever, kwargs={'poll_interval': .01})
        thread.start()
        descriptor = server.descriptor()
        body = {'event_id': event, 'kind': 'completed', 'text': 'Synthetic private report'}
        def send():
            return call_gateway(descriptor, '/v1/events', body=body,
                                registration=registration, credential=credential)
        def read():
            return call_gateway(descriptor, '/v1/events/' + event,
                                registration=registration, credential=credential)
        try:
            blocked = send()
            assert blocked['state'] == 'queued' and blocked['reason'] == 'provider_history_incompatible'
            assert blocked['no_dispatch'] and not native.frames and 'owner_epoch' not in blocked
            assert read() == blocked and send() == blocked
            # Stale/wrong/old owner metadata is not labelled a proven Cockpit incompatibility.
            native.evidence = {'ready': True, 'main_thread_id': main, 'status': 'idle'}
            unavailable = send()
            assert unavailable['state'] == 'queued'
            assert unavailable['reason'] == 'provider_history_preflight_unavailable' and not native.frames
            native.evidence = target(main, kind='other')
            native.evidence['provider_history']['evidence'] = 'native_thread_effective_provider'
            accepted = send()
            assert accepted['state'] == 'accepted' and len(native.frames) == 1 and 'reason' not in accepted
            assert accepted['payload_hash'] == blocked['payload_hash']
            assert send() == accepted and read() == accepted and len(native.frames) == 1
        finally:
            server.shutdown(); thread.join(3); server.server_close()

    # Restart the same private WAL; a compatible provider can release another
    # previously queued event with the same immutable UUID, without a resend of accepted events.
    with WorkerEvents(home / 'events.sqlite') as store:
        gateway = WorkerGateway(store, native, home, home / 'active.json')
        assert gateway.receipt(registration, credential, event) == accepted
        gateway.drain()
        assert len(native.frames) == 1
        pending = uid()
        native.evidence = target(main)
        queued = gateway.submit(registration, credential, dict(body, event_id=pending))
        assert queued['reason'] == 'provider_history_incompatible' and queued['state'] == 'queued'
    with WorkerEvents(home / 'events.sqlite') as store:
        gateway = WorkerGateway(store, native, home, home / 'active.json')
        assert gateway.receipt(registration, credential, pending)['reason'] == 'provider_history_incompatible'
        native.evidence = target(main)
        native.evidence['provider_history'].update(evidence='authenticated_provider_capability', capabilities={
            'protocol': 1, 'account_rebuild': True, 'standalone_host_results': ['cockdex.worker_event']})
        gateway.drain()
        delivered = gateway.receipt(registration, credential, pending)
        assert delivered['state'] == 'accepted' and delivered['payload_hash'] == queued['payload_hash']
        assert len(native.frames) == 2 and native.frames[-1]['event_id'] == pending
        gateway.drain()
        assert len(native.frames) == 2

print('PASS provider preflight: exact per-thread/epoch binding, Cockpit unknown/incompatible held, '
      'positive capability and other providers separated, malformed evidence denied, same-WAL queued reason '
      'survives reopen, same UUID/hash retries after compatible upgrade without changing event states')
