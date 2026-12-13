"""Opt-in model-free native control probe, confined to a temporary CODEX_HOME.

It never connects to Desktop chats, sends a turn or sets an active goal.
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
from control import AppServer, ControlError
from native_thread_controls import NativeThreadControls

parser = argparse.ArgumentParser()
parser.add_argument('engine', type=Path)
parser.add_argument('receipt', type=Path)
args = parser.parse_args()
engine = args.engine.resolve(strict=True)
receipt = {'engine_sha256': hashlib.sha256(engine.read_bytes()).hexdigest(),
           'isolated_home': True, 'inference_started': False, 'checks': {}}
events = []
with tempfile.TemporaryDirectory(prefix='cockdex-native-controls-', ignore_cleanup_errors=True) as temporary:
    home = Path(temporary)
    with patch.dict(os.environ, {'CODEX_HOME': str(home)}):
        connection = AppServer([str(engine), 'app-server', '--stdio'],
                               lambda _, event: events.append(event), home)
    class Owner:
        epoch = str(uuid.uuid4())
        alive = True
        def call_owner(self, method, params):
            value = connection.rpc(method, params, timeout=15)
            if method == 'thread/resume':
                receipt.setdefault('resume_readback', []).append({key: value.get(key) for key in (
                    'model', 'reasoningEffort', 'modelProvider', 'approvalPolicy', 'approvalsReviewer',
                    'sandbox', 'serviceTier', 'disabledPluginIds', 'activePermissionProfile')})
            return value
    try:
        connection.rpc('initialize', {'clientInfo': {'name': 'cockdex_native_controls_probe', 'version': '0.1.31'},
                                      'capabilities': {'experimentalApi': True}})
        connection.send({'method': 'initialized'})
        start = connection.rpc('thread/start', {'cwd': str(home), 'approvalPolicy': 'on-request',
                                                'sandbox': 'read-only'})
        target = start['thread']['id']
        service = NativeThreadControls(Owner(), ControlError)
        body = {'epoch': service.owner.epoch, 'thread_id': target}
        state = service.read(body)
        assert state['thread_id'] == target and state['goal'] is None
        receipt['checks']['read'] = True
        catalog = service.models(body)
        assert catalog['models']
        receipt['checks']['native_catalog'] = len(catalog['models'])
        def action(kind, **fields):
            result = service.mutate({**body, 'operation_id': str(uuid.uuid4()),
                                     'user_action': True, 'action': kind, **fields})
            assert result['state'] == 'accepted', result
            return result
        action('goal_set', objective='Model-free temporary Cockdex protocol check', status='paused')
        goal = service.read(body)['goal']
        assert goal['status'] == 'paused'
        receipt['checks']['paused_goal_readback'] = True
        action('goal_set', token_budget=123456)
        updated = service.read(body)['goal']
        assert updated['objective'] == goal['objective'] and updated['tokenBudget'] == 123456
        receipt['checks']['budget_preserves_objective'] = True
        action('goal_clear')
        assert service.read(body)['goal'] is None
        receipt['checks']['goal_clear_readback'] = True
        row = next((model for model in catalog['models'] if model['model'] == state['model']), catalog['models'][0])
        effort = next((entry['value'] for entry in row['efforts'] if entry['value'] == state['effort']),
                      row['efforts'][0]['value'])
        configured = action('configure', model=row['model'], effort=effort)
        receipt['checks']['configure_rights_preserved'] = configured['native']['model'] == row['model']
        after = service.read(body)
        assert after['model'] == row['model'] and after['effort'] == effort
        receipt['checks']['configure_readback'] = True
        alternate = next((entry for entry in catalog['models']
                          if entry['model'] != row['model'] and entry['efforts']), None)
        if alternate:
            chosen_effort = alternate['efforts'][0]['value']
            action('configure', model=alternate['model'], effort=chosen_effort)
            changed = service.read(body)
            assert changed['model'] == alternate['model'] and changed['effort'] == chosen_effort
            receipt['checks']['different_model_and_effort_readback'] = True
        assert not any(event.get('method') == 'turn/started' for event in events)
        receipt['checks']['no_turn_started'] = True
    finally:
        connection.close()
        receipt['child_exit_code'] = connection.process.poll()
        args.receipt.parent.mkdir(parents=True, exist_ok=True)
        args.receipt.write_text(json.dumps(receipt, indent=2), encoding='utf-8')
    # A Windows handle may briefly retain the now-empty root after native exit.
# TemporaryDirectory already removed the task-owned contents. Retry only its
# exact empty root, never another process or a recursive computed target.
for attempt in range(20):
    if not home.exists():
        break
    try:
        home.rmdir()
        break
    except OSError:
        time.sleep(.1)
receipt['temporary_home_removed'] = not home.exists()
args.receipt.write_text(json.dumps(receipt, indent=2), encoding='utf-8')
assert receipt['temporary_home_removed'], 'Temporary home root remains; inspect exact task directory'
print(json.dumps(receipt, indent=2))
