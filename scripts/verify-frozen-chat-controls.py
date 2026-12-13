"""Opt-in frozen Relay/native HTTP probe in a private temporary engine home.

Only a new temporary engine's own test thread is used. Never addresses or
modifies an existing Desktop conversation or the production registry/plan.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import uuid
from unittest.mock import patch
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from control import AppServer
from desktop_relay import RelayAdapter


def verify_tiers(connection, adapter, target, epoch, commands, receipt):
    """Compare the frozen HTTP projection directly with the private engine."""
    fast, = [item for item in commands if item['name'] == 'fast']
    assert fast['category'] == 'ui' and fast['ui'] == 'fast' and fast['available'] is True
    receipt['checks']['native_fast_picker_descriptor'] = True
    state = adapter.chat_controls_read(target, epoch)
    catalog = adapter.chat_controls_models(target, epoch)
    assert catalog['thread_id'] == target and catalog['epoch'] == epoch
    assert catalog['model_provider'] == state['model_provider']
    original = connection.rpc('model/list', {'limit': 100, 'includeHidden': False,
        'modelProvider': state['model_provider']}, timeout=20)
    expected = [item for item in original['data'] if not item.get('hidden')]
    assert [item['model'] for item in expected] == [item['model'] for item in catalog['models']]
    for item, projected in zip(expected, catalog['models']):
        assert projected['default_service_tier'] == item.get('defaultServiceTier')
        assert projected['service_tiers'] == [
            {key: tier[key] for key in ('id', 'name', 'description')}
            for tier in item.get('serviceTiers', [])]
    receipt['checks']['native_tier_catalog_matches_engine'] = True
    current, = [item for item in catalog['models'] if item['model'] == state['model']]
    advertised = [tier['id'] for tier in current['service_tiers']]
    receipt['tier_catalog'] = {'models': len(expected), 'current_model_tiers': len(advertised),
                               'models_with_tiers': sum(bool(m['service_tiers']) for m in catalog['models'])}
    baseline = connection.rpc('thread/resume', {'threadId': target, 'excludeTurns': True}, timeout=20)
    assert baseline['thread']['id'] == target and baseline['model'] == state['model']
    assert baseline['modelProvider'] == state['model_provider']

    def change(tier):
        body = {'thread_id': target, 'epoch': epoch, 'operation_id': str(uuid.uuid4()),
                'user_action': True, 'action': 'configure', 'service_tier': tier,
                'tier_model': state['model'], 'tier_model_provider': state['model_provider']}
        result = adapter.chat_controls_action(body)
        assert result['state'] == 'accepted', result.get('error')
        confirmed = result['native']['serviceTier']
        assert confirmed in ((None, 'default') if tier is None else (tier,))
        assert adapter.chat_controls_action(body) == result
        actual = connection.rpc('thread/resume', {'threadId': target, 'excludeTurns': True}, timeout=20)
        assert actual['thread']['id'] == target and actual['serviceTier'] == confirmed
        for key in ('model', 'reasoningEffort', 'modelProvider', 'cwd', 'approvalPolicy',
                    'approvalsReviewer', 'sandbox', 'activePermissionProfile', 'disabledPluginIds'):
            assert (key in actual) == (key in baseline) and actual.get(key) == baseline.get(key), key
        readback = adapter.chat_controls_read(target, epoch)
        if 'service_tier' in readback:
            assert readback['service_tier'] == confirmed

    # A default or a legacy speed hint alone never authorizes a selectable tier.
    unknown = 'unadvertised-' + uuid.uuid4().hex
    assert unknown not in advertised
    rejected = adapter.chat_controls_action({'thread_id': target, 'epoch': epoch,
        'operation_id': str(uuid.uuid4()), 'user_action': True, 'action': 'configure',
        'service_tier': unknown, 'tier_model': state['model'], 'tier_model_provider': state['model_provider']})
    assert rejected['state'] == 'rejected' and rejected['retry_safe'] is True
    unchanged = connection.rpc('thread/resume', {'threadId': target, 'excludeTurns': True}, timeout=20)
    assert unchanged.get('serviceTier') == baseline.get('serviceTier')
    receipt['checks']['native_unadvertised_tier_rejected'] = True
    if advertised:
        change(next((value for value in advertised if value != baseline.get('serviceTier')), advertised[0]))
        receipt['checks']['native_advertised_tier_roundtrip'] = True
    else:
        receipt['checks']['native_empty_tier_catalog'] = True
    change(None)
    receipt['checks']['native_tier_clear_roundtrip'] = True


parser = argparse.ArgumentParser()
parser.add_argument('helper', type=Path)
parser.add_argument('reviewed_plan', type=Path)
parser.add_argument('receipt', type=Path)
parser.add_argument('--commands', action='store_true', help='Verify read catalogs and model-free fixture actions')
parser.add_argument('--tiers', action='store_true', help='Also verify /fast and tier settings on the private thread')
args = parser.parse_args()
if args.tiers and not args.commands:
    parser.error('--tiers requires --commands')
helper = args.helper.resolve(strict=True)
source_plan = args.reviewed_plan.resolve(strict=True)
plan = json.loads(source_plan.read_text(encoding='utf-8'))
assert plan['enabled'] is True and plan['reviewed'] is True
before = hashlib.sha256(source_plan.read_bytes()).hexdigest()
receipt = {'helper_sha256': hashlib.sha256(helper.read_bytes()).hexdigest(), 'checks': {},
           'new_temporary_engine_only': True, 'production_registry_untouched': True,
           'inference_started': False}
events = []
fixture = tempfile.TemporaryDirectory(prefix='cockdex-frozen-controls-', ignore_cleanup_errors=True)
with fixture as folder:
    root = Path(folder)
    home = root / 'home'
    home.mkdir()
    registry = root / 'relay/active.json'
    plan = {**plan, 'registry': str(registry), 'workerEventsEnabled': False}
    plan.pop('nativeContextRecovery', None)
    fixture_plan = root / 'review.json'
    fixture_plan.write_text(json.dumps(plan), encoding='utf-8')
    with patch.dict(os.environ, {'CODEX_HOME': str(home)}):
        connection = AppServer([str(helper), '--plan', str(fixture_plan), '--', 'app-server'],
                               lambda _, event: events.append(event), root)
    try:
        connection.rpc('initialize', {'clientInfo': {'name': 'cockdex_frozen_controls_qa', 'version': '0.1.31'},
                                      'capabilities': {'experimentalApi': True}}, timeout=20)
        connection.send({'method': 'initialized'})
        deadline = time.monotonic() + 10
        while not registry.exists() and time.monotonic() < deadline:
            time.sleep(.05)
        adapter = RelayAdapter(registry)
        features = adapter.features()
        assert features['alive'] is True and features['native_chat_controls'] is True, features
        assert features.get('worker_events') is not True
        receipt['checks']['frozen_native_controls_feature'] = True
        native = connection.rpc('thread/start', {'cwd': str(home), 'approvalPolicy': 'on-request',
                                                 'sandbox': 'read-only'}, timeout=20)
        target, epoch = native['thread']['id'], features['epoch']
        state = adapter.chat_controls_read(target, epoch)
        models = adapter.chat_controls_models(target, epoch)
        assert state['thread_id'] == target and models['models']
        receipt['checks']['http_read_and_dynamic_models'] = True
        # Materialize this private test conversation without an inference turn.
        # A just-started, never-saved thread has no rollout for resume readback.
        goal_action = {'thread_id': target, 'epoch': epoch, 'operation_id': str(uuid.uuid4()),
                       'user_action': True, 'action': 'goal_set', 'objective': 'Frozen temporary protocol test',
                       'status': 'paused'}
        assert adapter.chat_controls_action(goal_action)['state'] == 'accepted'
        assert adapter.chat_controls_read(target, epoch)['goal']['objective'] == goal_action['objective']
        receipt['checks']['paused_goal_materializes_private_fixture'] = True
        choices = [model for model in models['models'] if model['model'] != state['model'] and model['efforts']]
        row = next((model for model in choices if args.tiers and model.get('service_tiers')), choices[0])
        action = {'thread_id': target, 'epoch': epoch, 'operation_id': str(uuid.uuid4()),
                  'user_action': True, 'action': 'configure', 'model': row['model'],
                  'effort': row['efforts'][0]['value']}
        result = adapter.chat_controls_action(action)
        assert result['state'] == 'accepted', result
        assert adapter.chat_controls_action(action) == result
        configured = adapter.chat_controls_read(target, epoch)
        assert configured['model'] == action['model'] and configured['effort'] == action['effort']
        receipt['checks']['http_configure_rights_and_readback'] = True
        clear = {key: goal_action[key] for key in ('thread_id', 'epoch', 'user_action')}
        clear.update(operation_id=str(uuid.uuid4()), action='goal_clear')
        assert adapter.chat_controls_action(clear)['state'] == 'accepted'
        assert adapter.chat_controls_read(target, epoch)['goal'] is None
        receipt['checks']['http_native_goal_roundtrip'] = True
        if args.commands:
            assert features.get('native_chat_commands') is True and features.get('native_chat_commands_protocol') == 1
            registry_rows = adapter.chat_controls_commands(target, epoch)
            assert len(registry_rows['commands']) > 30
            if args.tiers:
                verify_tiers(connection, adapter, target, epoch, registry_rows['commands'], receipt)
            for catalog in ('permissions', 'modes'):
                page = adapter.chat_controls_query({'thread_id': target, 'epoch': epoch, 'catalog': catalog, 'limit': 25})
                assert isinstance(page['items'], list) and page['thread_id'] == target
                receipt['checks']['native_catalog_' + catalog] = len(page['items'])
            rename = {'thread_id': target, 'epoch': epoch, 'operation_id': str(uuid.uuid4()),
                      'user_action': True, 'action': 'rename', 'name': 'Isolated032 protocol fixture'}
            renamed = adapter.chat_controls_action(rename)
            assert renamed['state'] == 'accepted', renamed
            assert adapter.chat_controls_read(target, epoch)['name'] == rename['name']
            receipt['checks']['native_rename_readback'] = True
            for mode in ('plan', 'default'):
                change_mode = {'thread_id': target, 'epoch': epoch, 'operation_id': str(uuid.uuid4()),
                               'user_action': True, 'action': 'plan', 'mode': mode}
                changed_mode = adapter.chat_controls_action(change_mode)
                assert changed_mode['state'] == 'accepted', changed_mode
                receipt['checks']['native_mode_' + mode + '_rights_readback'] = True
            assert adapter.chat_controls_read(target, epoch)['resume']['available'] is False
            receipt['checks']['empty_native_thread_not_resumable'] = True
        assert not any(event.get('method') == 'turn/started' for event in events)
        receipt['checks']['no_inference_turn'] = True
    finally:
        connection.close()
        receipt['process_exit_code'] = connection.process.poll()
        receipt['private_registry_removed'] = not registry.exists()
        receipt['production_plan_unchanged'] = hashlib.sha256(source_plan.read_bytes()).hexdigest() == before
        args.receipt.parent.mkdir(parents=True, exist_ok=True)
        args.receipt.write_text(json.dumps(receipt, indent=2), encoding='utf-8')
for _ in range(80):
    if not root.exists():
        break
    try:
        # A temporary plugin clone can finish just after the private engine exits.
        fixture.cleanup()
        if root.exists():
            time.sleep(.1)
    except OSError:
        time.sleep(.1)
receipt['temporary_root_removed'] = not root.exists()
args.receipt.write_text(json.dumps(receipt, indent=2), encoding='utf-8')
assert receipt['temporary_root_removed']
print(json.dumps(receipt, indent=2))
