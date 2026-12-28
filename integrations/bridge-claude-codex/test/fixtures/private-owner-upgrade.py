"""Temporary IPC test double only. Never creates a Codex process or thread."""
import json
import os
from pathlib import Path
import sys
from multiprocessing.connection import Listener
from types import SimpleNamespace

runtime, state, thread, name, log = sys.argv[1:]
sys.path.insert(0, runtime)
from worker_host import address, receive_json, send_json
from worker_rpc import validated_request

state = Path(state)
state.mkdir(parents=True, exist_ok=True)
# Deliberately synthetic and scoped to this throwaway fixture directory.
key = bytes(range(32))
(state / 'ipc.key').write_text(key.hex())
(state / 'lifecycle.json').write_text(json.dumps({'status': 'created', 'thread_id': thread}))
status = {'pid': os.getpid(), 'thread_id': thread, 'name': name, 'model': 'gpt-6.1-sol', 'effort': 'high',
          'status': 'idle', 'execution_route': 'private', 'pending_requests': [],
          'execution_guard': {'process_memory_bytes': 24 * 1024 ** 3,
                              'process_memory_limit': 'windows-private-job-per-process-commit'}}
(state / 'fixture-status.json').write_text(json.dumps(status))
with Listener(address(state), family='AF_PIPE' if os.name == 'nt' else 'AF_UNIX', authkey=key) as listener:
    print(json.dumps({'ready': True, 'pid': os.getpid()}), flush=True)
    while True:
        with listener.accept() as pipe:
            message = receive_json(pipe)
            if message.get('command') == 'rpc':
                request = message['request']
                method, params = validated_request(SimpleNamespace(execution_route='private', thread_id=thread,
                    model='gpt-6.1-sol', effort='high'), request)
                assert params['threadId'] == thread
                if method == 'thread/read':
                    reply = {'result': {'thread': {'id': thread, 'status': {'type': 'idle'}}}}
                else:
                    assert method == 'turn/start'
                    assert params['model'] == 'gpt-6.1-sol' and params['effort'] == 'high'
                    with open(log, 'a', encoding='utf-8') as output:
                        output.write(json.dumps({'message_id': params['clientUserMessageId'], 'thread_id': thread}) + '\n')
                    reply = {'result': {'turn': {'id': 'fixture-' + params['clientUserMessageId'], 'status': 'inProgress'}}}
            else:
                assert message.get('command') == 'status'
                reply = status
            send_json(pipe, reply)
