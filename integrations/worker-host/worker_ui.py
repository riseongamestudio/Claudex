"""Finite native UI adapter to one registered private worker's existing IPC.

Never creates, resumes, recovers or falls back to another app-server. Input is
one bounded JSON object on stdin; responses contain no exception/body details.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import threading
import uuid

sys.dont_write_bytecode = True
from worker_host import request, model_rows, image_input, MAX_IPC

MAX = 1024 * 1024


def read(file):
    file = Path(file)
    if file.is_symlink() or not file.is_file() or file.stat().st_size > MAX: raise ValueError('registration')
    value = json.loads(file.read_bytes())
    if not isinstance(value, dict): raise ValueError('registration')
    return value


def registration(state, thread):
    uuid.UUID(thread)
    state = Path(state).resolve()
    life, op = read(state / 'lifecycle.json'), read(state / 'operation.json')
    worker = op.get('worker', {})
    identity = json.dumps([op.get('actor'), op.get('operation_id')], ensure_ascii=False, separators=(',', ':'))
    if (state.parent.name != 'worker-starts' or hashlib.sha256(identity.encode()).hexdigest() != state.name
            or life.get('status') not in ('created', 'adopted') or life.get('thread_id') != thread
            or op.get('v') != 1 or op.get('phase') != 'complete' or op.get('execution_route') != 'private'
            or worker.get('thread_id') != thread or Path(worker.get('state_dir', '')).resolve() != state
            or not isinstance(worker.get('pid'), int) or isinstance(worker.get('pid'), bool) or worker['pid'] <= 0):
        raise ValueError('registration')
    if life['status'] == 'adopted':
        if op.get('kind') != 'worker-handoff' or life.get('handoff_id') != op.get('operation_id'):
            raise ValueError('adopted registration')
    else:
        delivery = op.get('result', {}).get('delivery', {})
        if (delivery.get('to') != {'app': 'codex', 'id': thread} or delivery.get('status') != 'submitted'
                or delivery.get('message_id') != op.get('operation_id')):
            raise ValueError('launch receipt')
    epoch = 'worker:' + str(op['operation_id']) + ':' + str(op.get('owner_recovery', {}).get('id', 'initial')) + ':' + str(worker['pid'])
    return worker, epoch


def bounded_ipc(state, body, timeout):
    result, failed = [], []
    def run():
        try: result.append(request(state, body))
        except Exception: failed.append(True)
    task = threading.Thread(target=run, daemon=True); task.start(); task.join(timeout)
    if task.is_alive() or failed or not result: raise TimeoutError('IPC unconfirmed')
    return result[0]


def execute(value, ipc=bounded_ipc):
    if not isinstance(value, dict) or value.get('action') not in ('state', 'send', 'models', 'configure'): raise ValueError('action')
    state, thread = value.get('state_dir'), value.get('thread_id')
    worker, epoch = registration(state, thread)
    if value.get('epoch') not in (None, epoch): raise ValueError('epoch')
    status = ipc(state, {'command': 'status'}, 2)
    if (status.get('thread_id') != thread or status.get('pid') != worker['pid'] or status.get('execution_route') != 'private'
            or status.get('name') != worker.get('name')
            or any(status.get('registration', status).get(key) != worker.get(key) for key in ('model', 'effort'))):
        raise ValueError('owner changed')
    ready = status.get('status') in ('idle', 'active') and status.get('host_closed') is not True
    if value['action'] == 'state':
        settings = status.get('turn_settings') or worker
        return {'thread_id': thread, 'epoch': epoch, 'control': ready, 'model': settings['model'], 'effort': settings['effort'],
                'status': {'type': status['status'] if ready else 'notLoaded'}, 'owner_status': status.get('status'),
                'host_closed': status.get('host_closed') is True,
                'goal': None, 'held_messages': None, 'access': None, 'send_only': True, 'managed_private': True}
    if value['action'] in ('models', 'configure'):
        latest, generation = registration(state, thread)
        if latest != worker or generation != epoch:
            raise ValueError('owner changed')
        target = {'thread_id': thread, 'expected_pid': worker['pid']}
        if value['action'] == 'models':
            if not ready:
                raise ValueError('offline')
            if status.get('models_version') == 1:
                reply = ipc(state, {'command': 'models', **target}, 9)
                if reply.get('pid') != worker['pid'] or reply.get('thread_id') != thread:
                    raise ValueError('catalog owner changed')
                rows = reply['models']
            else:
                # Pre-1.2.21 hosts have no model-list command. Only use Codex's
                # local list for display. The live engine validates every write.
                home = Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex')
                cache = home / 'models_cache.json'
                if cache.is_symlink() or not cache.is_file() or cache.stat().st_size > 16 * MAX:
                    raise ValueError('catalog')
                rows = list(model_rows(json.loads(cache.read_bytes())['models'], cached=True))
            return {'thread_id': thread, 'epoch': epoch, 'models': rows}
        operation = value.get('operation_id'); uuid.UUID(operation)
        def reject(reason):
            return {'thread_id': thread, 'operation_id': operation, 'state': 'rejected',
                    'may_have_sent': False, 'reason': reason}
        busy = 'Phiên đang chạy. Hãy đổi model hoặc mức suy luận khi lượt này kết thúc.'
        if not ready or status['status'] != 'idle':
            return reject(busy if ready else 'Phiên chưa kết nối.')
        pair = {'model': value.get('model'), 'effort': value.get('effort')}
        if not all(isinstance(v, str) and v.strip() and len(v) <= 100 for v in pair.values()):
            return reject('Chọn model và mức suy luận hợp lệ.')
        try:
            receipt = ipc(state, {'command': 'configure', **target, **pair}, 22)
        except TimeoutError:
            receipt = {}
        if receipt.get('error'):
            return reject({'not_idle': busy, 'unsupported_model_effort': 'Tài khoản không hỗ trợ lựa chọn này.',
                           'configuration_not_saved': 'Không lưu được cấu hình.'}.get(
                               receipt['error'], 'Không xác minh được cấu hình từ phiên đang mở.'))
        accepted = (receipt.get('configured') is True and receipt.get('pid') == worker['pid']
                    and receipt.get('thread_id') == thread and all(receipt.get(k) == v for k, v in pair.items()))
        return {'thread_id': thread, 'operation_id': operation, 'state': 'accepted' if accepted else 'uncertain',
                'accepted': accepted, 'may_have_sent': True}
    operation = value.get('operation_id'); uuid.UUID(operation)
    if not ready:
        reconnecting = (status.get('host_closed') is not True
                        and status.get('status') in ('starting', 'disconnected', 'degraded'))
        # Only the status probe ran. A timeout *after* send below has no such proof.
        return {'thread_id': thread, 'operation_id': operation, 'state': 'rejected',
                'accepted': False, 'may_have_sent': False, 'retry_before_dispatch': reconnecting,
                'reason_code': 'worker_not_ready' if reconnecting else 'worker_closed',
                'reason': 'Phiên làm việc chưa kết nối; tin chưa gửi.'}
    text = value.get('text')
    images = [] if value.get('images') is None else value['images']
    image_input(images)
    if not isinstance(text, str) or not (text.strip() or images) or len(text.encode()) > 900000: raise ValueError('text')
    if images and status.get('image_input_version') != 1:
        return {'thread_id': thread, 'operation_id': operation, 'state': 'rejected', 'may_have_sent': False,
                'reason': 'Phiên đang dùng bản cũ chưa hỗ trợ ảnh. Tin chưa gửi.'}
    packet = {'command': 'send', 'operation_id': operation, 'text': text}
    if images: packet['images'] = images
    # Recheck the catalog generation immediately before contacting its sole IPC.
    latest, generation = registration(state, thread)
    if latest != worker or generation != epoch: raise ValueError('owner changed')
    try: receipt = ipc(state, packet, 26)
    except Exception:
        return {'thread_id': thread, 'operation_id': operation, 'state': 'uncertain', 'may_have_sent': True}
    accepted = receipt.get('status') == 'accepted' and receipt.get('thread_id') == thread
    return {'thread_id': thread, 'operation_id': operation, 'state': 'accepted' if accepted else 'uncertain', 'accepted': accepted, 'may_have_sent': True}


def main():
    if hasattr(sys.stdout, 'reconfigure'): sys.stdout.reconfigure(encoding='utf-8')
    try:
        raw = sys.stdin.buffer.read(MAX_IPC + 1)
        if len(raw) > MAX_IPC: raise ValueError('size')
        reply = execute(json.loads(raw))
    except Exception:
        reply = {'error': 'Không xác minh được phiên làm việc. Tin chưa gửi qua tuyến khác.'}
    print(json.dumps(reply, ensure_ascii=False, allow_nan=False))


if __name__ == '__main__': main()
