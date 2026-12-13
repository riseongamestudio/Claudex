"""Synthetic owner RPC fixtures only. Never opens a native connection or model."""
from pathlib import Path
import copy
import sys
import json
import tempfile
import threading
from types import SimpleNamespace
import unittest
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from native_thread_controls import NativeThreadControls

TARGET = '00000000-0000-0000-0000-000000000001'
FOREIGN = '00000000-0000-0000-0000-000000000002'
EPOCH = '00000000-0000-0000-0000-000000000003'


class Error(Exception):
    def __init__(self, message, status=409):
        super().__init__(message)
        self.status = status


class Owner:
    epoch, alive, commands_verified = EPOCH, True, True

    def __init__(self):
        self.calls = []
        self.status = 'idle'
        self.updates = 0
        self.before_hook = None
        self.after_hook = None
        self.catalog_hook = None
        self.lose_write_response = False
        self.state = {'thread': {'id': TARGET}, 'model': 'model-a', 'reasoningEffort': 'high',
            'modelProvider': 'fixture-provider', 'cwd': 'D:/Synthetic', 'approvalPolicy': 'on-request',
            'approvalsReviewer': 'user', 'sandbox': {'type': 'workspace-write'},
            'activePermissionProfile': {'id': 'exact-profile', 'source': 'fixture'},
            'serviceTier': 'ordinary', 'disabledPluginIds': ['plugin-a'],
            'collaborationMode': {'mode': 'default', 'settings': {'model': 'model-a'}},
            'multiAgentMode': 'fixture-value', 'runtimeWorkspaceRoots': ['D:/Synthetic'],
            'instructionSources': [{'path': 'D:/Synthetic/AGENTS.md'}]}
        tier = lambda key: {'id': key, 'name': 'Native '+key, 'description': 'Advertised '+key}
        self.catalog = [{'id': 'a', 'model': 'model-a', 'displayName': 'A',
            'supportedReasoningEfforts': [{'reasoningEffort': 'high'}, {'reasoningEffort': 'low'}],
            'serviceTiers': [tier('ordinary'), tier('latency-x')], 'defaultServiceTier': 'ordinary'},
            {'id': 'b', 'model': 'model-b', 'displayName': 'B',
             'supportedReasoningEfforts': [{'reasoningEffort': 'low'}],
             'serviceTiers': [tier('other-tier')], 'defaultServiceTier': None}]

    def call_owner(self, method, params):
        self.calls.append((method, copy.deepcopy(params)))
        if 'threadId' in params:
            assert params['threadId'] == TARGET
        if method == 'thread/read':
            return {'thread': {**self.state['thread'], 'model': self.state['model'],
                'reasoningEffort': self.state.get('reasoningEffort'),
                'modelProvider': self.state['modelProvider'], **({'serviceTier': self.state['serviceTier']} if 'serviceTier' in self.state else {}),
                'status': {'type': self.status}}}
        if method == 'thread/goal/get':
            return {'goal': None}
        if method == 'model/list':
            assert params['modelProvider'] == self.state['modelProvider']
            result = {'data': copy.deepcopy(self.catalog), 'nextCursor': None}
            if self.catalog_hook:
                self.catalog_hook(self, result)
            return result
        if method == 'thread/resume':
            assert params == {'threadId': TARGET, 'excludeTurns': True}
            result = copy.deepcopy(self.state)
            hook = self.after_hook if self.updates else self.before_hook
            if hook:
                hook(self, result)
            return result
        if method == 'thread/settings/update':
            self.updates += 1
            for key in ('model', 'serviceTier'):
                if key in params:
                    self.state[key] = copy.deepcopy(params[key])
            if 'effort' in params:
                self.state['reasoningEffort'] = params['effort']
            if self.lose_write_response:
                raise Error('Synthetic lost response after apply', 504)
            return {}
        raise AssertionError('Unexpected RPC '+method)


def body(**extra):
    if 'service_tier' in extra:
        extra.setdefault('tier_model', extra.get('model', 'model-a'))
        extra.setdefault('tier_model_provider', 'fixture-provider')
    return {'thread_id': TARGET, 'epoch': EPOCH, 'operation_id': str(uuid.uuid4()),
        'user_action': True, 'action': 'configure', **extra}


class TierTests(unittest.TestCase):
    def fresh(self):
        owner = Owner()
        return owner, NativeThreadControls(owner, Error)

    def test_service_and_loopback_relay_preserve_selection_and_durable_receipt(self):
        from chat_controls import ChatControls
        from desktop_relay import Relay, RelayHTTP, RelayAdapter
        owner = Owner()
        relay = Relay(lambda _: None, native_chat_controls=True)
        relay.call_owner = owner.call_owner
        server = RelayHTTP(relay, 'a' * 64)
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            with tempfile.TemporaryDirectory(prefix='service-tier-http-') as tmp:
                folder = Path(tmp)
                registry = folder / 'active.json'
                registry.write_text(json.dumps({'schemaVersion': 1, 'url': server.origin,
                    'token': 'a' * 64, 'epoch': relay.epoch}), encoding='utf8')
                external = SimpleNamespace(metadata=lambda _: {'desktop': True}, relay=RelayAdapter(registry))
                controller = SimpleNamespace(lock=threading.RLock(), threads={})
                service = ChatControls(folder / 'service', controller, external)
                query = {'thread_id': TARGET}
                rows = service.perform('commands', query)['commands']
                self.assertTrue(any(row.get('ui') == 'fast' and row['available'] for row in rows))
                catalog = service.perform('models', query)
                self.assertEqual(catalog['models'][0]['service_tiers'], owner.catalog[0]['serviceTiers'])
                for selection in ('latency-x', None):
                    request = body(epoch=relay.epoch, service_tier=selection)
                    result = service.perform('action', request)
                    self.assertEqual(result['state'], 'accepted', result.get('error'))
                    self.assertEqual(result['native']['serviceTier'], selection)
                    before = len(owner.calls)
                    service = ChatControls(folder / 'service', controller, external)
                    self.assertEqual(service.perform('action', request), result)
                    self.assertEqual(len(owner.calls), before)
                self.assertEqual(owner.updates, 2)
        finally:
            server.shutdown()
            server.server_close()
            worker.join(3)

    def test_fast_is_a_single_ui_picker_gated_by_owner_protocol(self):
        owner, controls = self.fresh()
        for status in ('idle', 'active'):
            owner.status = status
            for verified in (True, False):
                owner.commands_verified = verified
                commands = controls.commands({'thread_id': TARGET, 'epoch': EPOCH})['commands']
                rows = [row for row in commands if row['name'] == 'fast']
                self.assertEqual(len(rows), 1)
                self.assertEqual(rows[0]['category'], 'ui')
                self.assertEqual(rows[0]['ui'], 'fast')
                self.assertEqual(rows[0]['available'], verified)
        self.assertEqual({method for method, _ in owner.calls}, {'thread/read'})

    def test_read_and_notifications_preserve_absent_vs_null_tiers(self):
        owner, controls = self.fresh()
        owner.status = 'active'
        for fields in ({'serviceTier': 'ordinary'}, {'serviceTier': None}, {}):
            owner.state.pop('serviceTier', None)
            owner.state.update(fields)
            controls.observe('thread/settings/updated', {'threadId': TARGET,
                'threadSettings': {'model': 'model-a', **fields}})
            result = controls.read({'thread_id': TARGET, 'epoch': EPOCH})
            self.assertEqual(result['observed']['settings'], {'model': 'model-a', **fields})
            self.assertEqual('service_tier' in result, 'serviceTier' in fields)
            self.assertEqual(result.get('service_tier'), fields.get('serviceTier'))
        self.assertEqual(owner.updates, 0)

    def test_catalog_exposes_only_advertised_names_descriptions_and_default(self):
        owner, controls = self.fresh()
        result = controls.models({'thread_id': TARGET, 'epoch': EPOCH})
        self.assertEqual(result['model_provider'], 'fixture-provider')
        first = result['models'][0]
        self.assertEqual(first['default_service_tier'], 'ordinary')
        self.assertEqual(first['service_tiers'], owner.catalog[0]['serviceTiers'])
        self.assertNotIn('fast', str(first))
        self.assertNotIn('price', str(first))
        self.assertEqual(owner.updates, 0)

    def test_tier_only_payload_exact_readback_preservation_and_active_scope(self):
        for status in ('idle', 'active'):
            owner, controls = self.fresh()
            owner.status = status
            before = copy.deepcopy(owner.state)
            result = controls.mutate(body(service_tier='latency-x'))
            self.assertEqual(result['state'], 'accepted')
            self.assertEqual([p for m,p in owner.calls if m == 'thread/settings/update'],
                [{'threadId': TARGET, 'serviceTier': 'latency-x'}])
            expected = {**before, 'serviceTier': 'latency-x'}
            self.assertEqual(owner.state, expected)
            self.assertEqual(result['native'], expected)

    def test_omission_preserves_null_explicitly_clears_and_model_pair_selects(self):
        owner, controls = self.fresh()
        result = controls.mutate(body(model='model-a', effort='low'))
        self.assertEqual(result['state'], 'accepted')
        self.assertEqual(owner.state['serviceTier'], 'ordinary')
        self.assertNotIn('serviceTier', [p for m,p in owner.calls if m == 'thread/settings/update'][-1])
        result = controls.mutate(body(service_tier=None))
        self.assertEqual(result['state'], 'accepted')
        self.assertIsNone(result['native']['serviceTier'])
        result = controls.mutate(body(model='model-b', effort='low', service_tier='other-tier'))
        self.assertEqual(result['state'], 'accepted')
        self.assertEqual([p for m,p in owner.calls if m == 'thread/settings/update'][-1],
            {'threadId': TARGET, 'model': 'model-b', 'effort': 'low', 'serviceTier': 'other-tier'})

    def test_clear_normalized_by_engine_never_accepts_other_tiers(self):
        for value, expected in [('default', 'accepted'), ('priority', 'uncertain'), ('ordinary', 'uncertain')]:
            owner, controls = self.fresh()
            owner.after_hook = lambda _, result: result.update(serviceTier=value)
            result = controls.mutate(body(service_tier=None))
            self.assertEqual(result['state'], expected)
            self.assertEqual(owner.updates, 1)

    def test_invalid_or_other_model_tier_never_writes(self):
        for tier in ('fast', 'other-tier', '', ' ', 'a\0b', True, 1, [], {}):
            owner, controls = self.fresh()
            try:
                result = controls.mutate(body(service_tier=tier))
                self.assertEqual(result['state'], 'rejected')
            except Error:
                pass
            self.assertEqual(owner.updates, 0)
        owner, controls = self.fresh()
        owner.catalog[0]['serviceTiers'] = []
        self.assertEqual(controls.mutate(body(service_tier='ordinary'))['state'], 'rejected')
        self.assertEqual(owner.updates, 0)

    def test_malformed_catalog_bounds_duplicates_and_no_tier_inference(self):
        for mutate in (
            lambda row: row.update(serviceTiers=None),
            lambda row: row['serviceTiers'].append(copy.deepcopy(row['serviceTiers'][0])),
            lambda row: row['serviceTiers'][0].pop('description'),
            lambda row: row['serviceTiers'][0].update(id='x'*257),
            lambda row: row.update(defaultServiceTier=12),
            lambda row: row.update(serviceTiers=[{}]*33),
        ):
            owner, controls = self.fresh()
            mutate(owner.catalog[0])
            with self.assertRaises(Error):
                controls.models({'thread_id': TARGET, 'epoch': EPOCH})
            self.assertEqual(owner.updates, 0)
        owner, controls = self.fresh()
        owner.catalog[0].pop('serviceTiers')
        owner.catalog[0]['additionalSpeedTiers'] = ['fast']
        self.assertEqual(controls.models({'thread_id': TARGET, 'epoch': EPOCH})['models'][0]['service_tiers'], [])

    def test_duplicate_model_or_provider_change_rejects_before_write(self):
        owner, controls = self.fresh()
        owner.catalog.append(copy.deepcopy(owner.catalog[0]))
        self.assertEqual(controls.mutate(body(service_tier='latency-x'))['state'], 'rejected')
        self.assertEqual(owner.updates, 0)
        owner, controls = self.fresh()
        owner.before_hook = lambda _, value: value.update(modelProvider='different-provider')
        self.assertEqual(controls.mutate(body(service_tier='latency-x'))['state'], 'uncertain')
        self.assertEqual(owner.updates, 0)

    def test_real_baseline_model_selects_catalog_not_thread_snapshot(self):
        owner, controls = self.fresh()
        owner.catalog[1]['serviceTiers'].append(copy.deepcopy(owner.catalog[0]['serviceTiers'][1]))
        owner.before_hook = lambda _, value: value.update(model='model-b', reasoningEffort='low')
        self.assertEqual(controls.mutate(body(service_tier='latency-x'))['state'], 'rejected')
        self.assertEqual(owner.updates, 0)

    def test_catalog_context_is_required_and_never_forwarded(self):
        for missing in ('tier_model', 'tier_model_provider'):
            owner, controls = self.fresh()
            request = body(service_tier='latency-x')
            request.pop(missing)
            with self.assertRaises(Error):
                controls.mutate(request)
            self.assertEqual(owner.calls, [])
        for change in ({'tier_model':'model-b'}, {'tier_model_provider':'other-provider'}):
            owner, controls = self.fresh()
            self.assertEqual(controls.mutate(body(service_tier='latency-x', **change))['state'], 'rejected')
            self.assertEqual(owner.updates, 0)
        owner, controls = self.fresh()
        with self.assertRaises(Error):
            controls.mutate(body(model='model-a', effort='low', tier_model='model-a'))
        self.assertEqual(owner.calls, [])

    def test_model_only_configuration_omits_tier_and_keeps_presence(self):
        owner, controls = self.fresh()
        owner.state.pop('serviceTier')
        owner.after_hook = lambda _, value: value.update(serviceTier=None)
        self.assertEqual(controls.mutate(body(model='model-a', effort='low'))['state'], 'uncertain')
        self.assertNotIn('serviceTier', [p for m,p in owner.calls if m == 'thread/settings/update'][-1])

    def test_readback_drift_wrong_target_and_absent_vs_null_are_uncertain(self):
        drifts = [lambda _, value: value.update(serviceTier='ordinary'),
            lambda _, value: value.pop('serviceTier'),
            lambda _, value: value['thread'].update(id=FOREIGN),
            lambda _, value: value.update(model='model-b'),
            lambda _, value: value.update(reasoningEffort='low')]
        for key in ('modelProvider','cwd','approvalPolicy','approvalsReviewer','sandbox',
                    'activePermissionProfile','collaborationMode','disabledPluginIds',
                    'multiAgentMode','runtimeWorkspaceRoots','instructionSources'):
            drifts.append(lambda _, value, key=key: value.pop(key))
            drifts.append(lambda _, value, key=key: value.update({key: None}))
        for drift in drifts:
            owner, controls = self.fresh()
            owner.after_hook = drift
            request = body(service_tier='latency-x')
            result = controls.mutate(request)
            self.assertEqual(result['state'], 'uncertain')
            self.assertFalse(result['retry_safe'])
            before = len(owner.calls)
            self.assertEqual(controls.mutate(request), result)
            self.assertEqual(len(owner.calls), before)
            self.assertEqual(owner.updates, 1)

    def test_human_epoch_protocol_fields_and_idempotency(self):
        for change in ({'user_action':False}, {'epoch':FOREIGN}, {'thread_id':'invalid'},
                       {'operation_id':'invalid'}, {'model':'model-a'}, {'effort':'high'},
                       {'approvalPolicy':'never'}, {'serviceTier':'latency-x'}):
            owner, controls = self.fresh()
            with self.assertRaises(Error):
                controls.mutate(body(service_tier='latency-x', **change))
            self.assertEqual(owner.updates, 0)
        owner, controls = self.fresh()
        owner.commands_verified = False
        with self.assertRaises(Error):
            controls.mutate(body(service_tier='latency-x'))
        self.assertEqual(owner.calls, [])
        owner, controls = self.fresh()
        request = body(service_tier='latency-x')
        result = controls.mutate(request)
        before = len(owner.calls)
        self.assertEqual(controls.mutate(request), result)
        self.assertEqual(len(owner.calls), before)
        with self.assertRaises(Error):
            controls.mutate({**request, 'service_tier':None})
        self.assertEqual(len(owner.calls), before)

    def test_lost_response_and_epoch_change_do_not_replay(self):
        owner, controls = self.fresh()
        owner.lose_write_response = True
        request = body(service_tier='latency-x')
        result = controls.mutate(request)
        self.assertEqual(result['state'], 'uncertain')
        before = len(owner.calls)
        self.assertEqual(controls.mutate(request), result)
        self.assertEqual(len(owner.calls), before)
        self.assertEqual(owner.updates, 1)
        owner, controls = self.fresh()
        owner.catalog_hook = lambda owner, _: setattr(owner, 'epoch', FOREIGN)
        self.assertEqual(controls.mutate(body(service_tier='latency-x'))['state'], 'uncertain')
        self.assertEqual(owner.updates, 0)


if __name__ == '__main__':
    unittest.main()
