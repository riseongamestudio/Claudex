"""Provider routing notices remain distinct from assistant answers."""
from pathlib import Path
import sys
import tempfile
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from server import Session, SessionCache
from control import Controller

NOTICE = 'Yêu cầu thất bại. Đã đổi tài khoản để tiếp tục.'
ITEM = 'msg_cockpit_switch_' + uuid.uuid4().hex

with tempfile.TemporaryDirectory(prefix='cockpit-provider-notice-') as folder:
    path = Path(folder) / ('rollout-' + str(uuid.uuid4()) + '.jsonl')
    path.write_text('', encoding='utf-8')
    session = Session(path, path.stat())

    def consume(payload):
        session.consume({'type': 'response_item', 'timestamp': '2026-12-14T05:00:00Z', 'payload': payload})

    consume({'type': 'message', 'role': 'assistant', 'id': ITEM,
             'phase': 'commentary', 'content': [{'type': 'output_text', 'text': NOTICE}]})
    assert session.timeline[-1]['kind'] == 'provider_notice'
    assert session.last_assistant == '' and not session.has_final_message
    consume({'type': 'message', 'role': 'assistant', 'id': ITEM,
             'phase': 'commentary', 'content': [{'type': 'output_text', 'text': NOTICE}]})
    assert sum(row['kind'] == 'provider_notice' for row in session.timeline) == 1
    consume({'type': 'message', 'role': 'assistant', 'id': 'msg_regular',
             'phase': 'final_answer', 'content': [{'type': 'output_text', 'text': NOTICE}]})
    assert session.timeline[-1]['kind'] == 'assistant'
    assert session.has_final_message and session.last_assistant == NOTICE

    controller = Controller(folder, ROOT)
    tid = str(uuid.uuid4())
    thread = {'id': tid, 'title': 'Fixture', 'status': 'running', 'turn_id': 'turn', 'messages': []}
    controller._message(thread, ITEM, 'assistant', NOTICE)
    assert thread['messages'][0]['role'] == 'provider_notice'
    assert SessionCache.VERSION >= 6

print('PASS provider notices have separate identity and cannot become assistant results')
