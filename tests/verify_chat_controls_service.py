"""Existing-owner routing and durable dispatch boundary; no live native writes."""
from pathlib import Path
import copy
import json
import sys
import tempfile
import threading
import uuid
from types import SimpleNamespace
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from chat_controls import ChatControls
from control import ControlError
from desktop_relay import RelayError

TARGET, EPOCH = [str(uuid.uuid4()) for _ in range(2)]

class Controller:
    def __init__(self):
        self.lock, self.actions = threading.RLock(), threading.Lock()
        self.threads, self.connection = {}, None
        self._released = set()
    def _connect(self):
        raise AssertionError('Reading controls must never launch an engine')

class Relay:
    def __init__(self):
        self.calls, self.enabled, self.fail, self.wrong = [], True, False, False
        self.epoch = EPOCH
    def features(self):
        return {'alive': True, 'native_chat_controls': self.enabled,
                'native_chat_controls_protocol': 1, 'epoch': self.epoch}
    def chat_controls_read(self, target, epoch):
        self.calls.append(('read', target, epoch))
        return {'thread_id': target, 'epoch': epoch, 'goal': None}
    def chat_controls_models(self, target, epoch):
        self.calls.append(('models', target, epoch))
        return {'thread_id': target, 'epoch': epoch, 'models': []}
    def chat_controls_action(self, body):
        self.calls.append(('action', copy.deepcopy(body)))
        if self.fail:
            raise RelayError('lost response', 504)
        return {'thread_id': str(uuid.uuid4()) if self.wrong else body['thread_id'],
                'epoch': body['epoch'], 'operation_id': body['operation_id'],
                'state': 'accepted', 'action': body['action']}

class External:
    def __init__(self):
        self.relay, self.cli = Relay(), Controller()
        self.item = {'desktop': True}
    def metadata(self, target):
        assert target == TARGET
        return self.item

def command(**extra):
    return {'thread_id': TARGET, 'epoch': EPOCH, 'operation_id': str(uuid.uuid4()),
            'action': 'compact', 'user_action': True, **extra}

def rejects(fn, status=None):
    try:
        fn()
    except ControlError as error:
        if status:
            assert error.status == status, (error.status, status)
    else:
        raise AssertionError('Expected rejection')

with tempfile.TemporaryDirectory() as folder:
    controller, external = Controller(), External()
    service = ChatControls(folder, controller, external)
    assert service.perform('read', {'thread_id': TARGET})['goal'] is None
    service.perform('models', {'thread_id': TARGET})
    for bad in [command(user_action=False), command(action='turn/start'), command(approvalPolicy='never'),
                command(epoch='bad'), command(operation_id='bad')]:
        before = len(external.relay.calls)
        rejects(lambda: service.perform('action', bad))
        assert len(external.relay.calls) == before
    body = command()
    result = service.perform('action', body)
    assert result['state'] == 'accepted'
    before = len(external.relay.calls)
    assert service.perform('action', body) == result
    # Restart keeps the receipt even when the native epoch changed.
    service = ChatControls(folder, controller, external)
    external.relay.epoch = str(uuid.uuid4())
    assert service.perform('action', body) == result
    assert len(external.relay.calls) == before
    rejects(lambda: service.perform('action', body | {'action': 'goal_clear'}), 409)
    rejects(lambda: service.perform('action', command()), 409)
    external.relay.epoch = EPOCH
    external.relay.fail = True
    lost = command()
    result = service.perform('action', lost)
    assert result['state'] == 'uncertain' and result['retry_safe'] is False
    before = len(external.relay.calls)
    service = ChatControls(folder, controller, external)
    external.relay.fail = False
    assert service.perform('action', lost) == result
    assert len(external.relay.calls) == before
    # A process dying after reservation leaves a durable uncertain tombstone.
    with service._db() as db:
        db.execute("UPDATE operations SET result=? WHERE id=?", (json.dumps(result), lost['operation_id']))
    assert ChatControls(folder, controller, external).perform('action', lost) == result
    external.relay.wrong = True
    assert service.perform('action', command())['state'] == 'uncertain'
    external.relay.wrong = False
    original_read = external.relay.chat_controls_read
    external.relay.chat_controls_read = lambda target, epoch: {'thread_id': str(uuid.uuid4()), 'epoch': epoch}
    rejects(lambda: service.perform('read', {'thread_id': TARGET}), 409)
    external.relay.chat_controls_read = original_read
    original_action = external.relay.chat_controls_action
    external.relay.chat_controls_action = lambda body: original_action(body) | {'action': 'goal_clear'}
    assert service.perform('action', command())['state'] == 'uncertain'
    external.relay.chat_controls_action = original_action
    external.relay.enabled = False
    rejects(lambda: service.perform('read', {'thread_id': TARGET}), 409)
    controller.threads[TARGET] = {'status': 'disconnected'}
    rejects(lambda: service.perform('read', {'thread_id': TARGET}), 409)
    controller.threads.clear()
    external.item = {'desktop': False}
    rejects(lambda: service.perform('read', {'thread_id': TARGET}), 409)
    # Never fall back to a fresh app-server when another client's owner is absent.
    external.item = None
    rejects(lambda: service.perform('read', {'thread_id': TARGET}), 404)

    class Connection:
        closed = False
        process = SimpleNamespace(poll=lambda: None)
        def __init__(self):
            self.calls, self.effort, self.status = [], 'high', 'idle'
        def rpc(self, method, params):
            self.calls.append((method, copy.deepcopy(params)))
            if method == 'thread/read':
                return {'thread': {'id': TARGET, 'status': {'type': self.status}, 'modelProvider': 'fixture',
                                   'model': 'fixture', 'reasoningEffort': self.effort}}
            if method == 'thread/goal/get':
                return {'goal': None}
            if method == 'model/list':
                return {'data': [{'id': 'fixture', 'model': 'fixture',
                                 'supportedReasoningEfforts': [{'reasoningEffort': 'low'},
                                                              {'reasoningEffort': 'high'}]}]}
            if method == 'thread/settings/update':
                self.effort = params['effort']
                return {}
            if method == 'thread/resume':
                assert set(params) == {'threadId', 'excludeTurns'}, 'Readback may not override rights'
                return {'thread': {'id': TARGET}, 'model': 'fixture', 'reasoningEffort': self.effort,
                        'modelProvider': 'fixture', 'cwd': folder, 'approvalPolicy': 'on-request',
                        'approvalsReviewer': 'user', 'sandbox': {'type': 'readOnly'}}
            raise AssertionError(method)
    controller.connection = Connection()
    controller.threads[TARGET] = {'status': 'idle'}
    owned = service.perform('read', {'thread_id': TARGET})
    assert owned['transport'] == 'desktop-owner-native'
    operation = command(epoch=owned['epoch'], action='configure', model='fixture', effort='low')
    assert service.perform('action', operation)['state'] == 'accepted'
    assert controller.connection.effort == 'low'
    # An active turn must use the native settings update without the extra
    # thread/resume that would restore the old active-turn effort.
    controller.connection.status = 'active'
    controller.connection.effort = 'high'
    controller.threads[TARGET] = {'status': 'active'}
    calls_before_active = len(controller.connection.calls)
    active_operation = command(epoch=owned['epoch'], action='configure', model='fixture', effort='low')
    assert service.perform('action', active_operation)['state'] == 'accepted'
    assert controller.connection.effort == 'low'
    assert not any(method == 'thread/resume' for method, _ in controller.connection.calls[calls_before_active:])
    old_observer = controller.chat_controls_observer
    old_observer.observe('thread/tokenUsage/updated', {'threadId': TARGET,
                         'tokenUsage': {'last': {'inputTokens': 77}, 'total': {'totalTokens': 99999}}})
    assert service.perform('read', {'thread_id': TARGET})['observed']['token_usage']['last']['inputTokens'] == 77
    controller.connection = Connection()
    replacement = service.perform('read', {'thread_id': TARGET})
    assert replacement['epoch'] != owned['epoch'] and replacement['observed'] == {}
    assert old_observer.owner.alive is False
    rejects(lambda: service.perform('action', command(epoch=owned['epoch'])), 409)
print('PASS chat control existing-owner routing, durable UUID receipts, restart and uncertain no-replay')
