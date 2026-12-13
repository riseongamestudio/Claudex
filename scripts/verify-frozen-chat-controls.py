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

parser = argparse.ArgumentParser()
parser.add_argument('helper', type=Path)
parser.add_argument('reviewed_plan', type=Path)
parser.add_argument('receipt', type=Path)
parser.add_argument('--commands', action='store_true', help='Verify optional032 read catalogs and model-free fixture actions')
args = parser.parse_args()
helper = args.helper.resolve(strict=True)
source_plan = args.reviewed_plan.resolve(strict=True)
plan = json.loads(source_plan.read_text(encoding='utf-8'))
assert plan['enabled'] is True and plan['reviewed'] is True
before = hashlib.sha256(source_plan.read_bytes()).hexdigest()
receipt = {'helper_sha256': hashlib.sha256(helper.read_bytes()).hexdigest(), 'checks': {},
           'new_temporary_engine_only': True, 'production_registry_untouched': True,
           'inference_started': False}
events = []
with tempfile.TemporaryDirectory(prefix='cockdex-frozen-controls-', ignore_cleanup_errors=True) as folder:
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
        row = next(model for model in models['models'] if model['model'] != state['model'] and model['efforts'])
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
for _ in range(20):
    if not root.exists():
        break
    try:
        root.rmdir()
        break
    except OSError:
        time.sleep(.1)
receipt['temporary_root_removed'] = not root.exists()
args.receipt.write_text(json.dumps(receipt, indent=2), encoding='utf-8')
assert receipt['temporary_root_removed']
print(json.dumps(receipt, indent=2))
