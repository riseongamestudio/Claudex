"""Goal-aware watchdog retry uses the native goal route before the new turn."""
import json
from pathlib import Path
import sys
import uuid
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from desktop_relay import Relay

THREAD = str(uuid.uuid4())
writes = []
relay = None
goal = {'threadId': THREAD, 'objective': 'Finish the selected work', 'status': 'blocked',
        'tokenBudget': 1000, 'tokensUsed': 10, 'timeUsedSeconds': 2}

def write(raw):
    frame = json.loads(raw); writes.append(frame)
    method, params = frame['method'], frame['params']
    if method == 'thread/read': result = {'thread': {'id': THREAD, 'status': {'type': 'idle'}}}
    elif method == 'thread/goal/get': result = {'goal': goal.copy()}
    elif method == 'thread/goal/set':
        assert params == {'threadId': THREAD, 'status': 'active', 'origin': 'automatic'}
        goal['status'] = 'active'; result = {'goal': goal.copy()}
    elif method == 'turn/start':
        assert params['input'][0]['text'].startswith('Tiếp tục công việc')
        result = {'turn': {'id': 'goal-retry-turn'}}
    else: raise AssertionError(method)
    relay.observe({'id': frame['id'], 'result': result})

relay = Relay(write)
body = {'epoch': relay.epoch, 'thread_id': THREAD, 'operation_id': str(uuid.uuid4()),
        'text': 'Tiếp tục công việc đang dở từ checkpoint hiện tại.', 'images': [], 'resume_goal': True}
result = relay.send_message(body)
assert result['accepted'] is True
assert [frame['method'] for frame in writes] == ['thread/read', 'thread/goal/get', 'thread/goal/set', 'turn/start']
assert goal['status'] == 'active'

writes.clear(); goal['status'] = 'paused'
blocked = {**body, 'operation_id': str(uuid.uuid4())}
try:
    relay.send_message(blocked)
except Exception as error:
    assert 'tạm dừng' in str(error)
else:
    raise AssertionError('A user-paused goal must never be resumed automatically')
assert [frame['method'] for frame in writes] == ['thread/read', 'thread/goal/get']
print('PASS watchdog goal retry: error-stopped goal reactivated natively before turn, paused goal preserved')
