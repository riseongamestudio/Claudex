"""Exercise real app-server requests against a private stdio MCP without a model."""
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading
import time

CASES = [(mode, action) for mode in ('form', 'url') for action in ('accept', 'decline', 'cancel')]
URL = 'https://example.invalid/cockdex-fixture'
SCHEMA = {'type': 'object', 'properties': {'sample': {'type': 'string'}}, 'required': ['sample']}


def fixture():
    for line in sys.stdin:
        msg = json.loads(line)
        method = msg.get('method')
        if method == 'initialize':
            result = {'protocolVersion': msg['params']['protocolVersion'], 'capabilities': {'tools': {}},
                      'serverInfo': {'name': 'fixture', 'version': '1'}}
        elif method == 'tools/list':
            result = {'tools': [{'name': 'ask', 'description': 'Isolated sample', 'inputSchema': {'type': 'object'}}]}
        elif method == 'tools/call':
            for index, (mode, action) in enumerate(CASES, 51):
                params = {'mode': mode, 'message': 'Isolated sample'}
                if mode == 'form':
                    params['requestedSchema'] = SCHEMA
                else:
                    params.update(url=URL, elicitationId='fixture-' + str(index))
                print(json.dumps({'jsonrpc': '2.0', 'id': index, 'method': 'elicitation/create',
                                  'params': params}), flush=True)
                answer = json.loads(next(sys.stdin))
                assert answer['id'] == index and answer['result']['action'] == action
                content = answer['result'].get('content')
                if (mode, action) == ('form', 'accept'):
                    assert content == {'sample': 'fixture-only'}
                else:
                    # Native URL acceptance can normalize absent content to an empty object.
                    assert content is None or content == {}
            result = {'content': [{'type': 'text', 'text': 'received-fixture-only'}]}
        else:
            continue
        print(json.dumps({'jsonrpc': '2.0', 'id': msg['id'], 'result': result}), flush=True)


def verify(engine, home):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
    from desktop_relay import Relay
    env = {k: os.environ[k] for k in ('PATH', 'SystemRoot', 'TEMP', 'TMP', 'LOCALAPPDATA', 'WINDIR', 'COMSPEC')
           if k in os.environ}
    env.update(CODEX_HOME=str(home), HOME=str(home), USERPROFILE=str(home), GIT_ALLOW_PROTOCOL='file')
    (home / 'config.toml').write_text('[mcp_servers.fixture]\ncommand = ' + json.dumps(sys.executable) +
        '\nargs = ' + json.dumps([str(Path(__file__).resolve()), '--fixture']) + '\n', encoding='utf-8')
    proc = subprocess.Popen([str(engine), 'app-server'], cwd=home, env=env, stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    messages = queue.Queue()

    def collect():
        for line in proc.stdout:
            messages.put(json.loads(line))

    def write(raw):
        proc.stdin.write(raw.rstrip() + b'\n')
        proc.stdin.flush()

    threading.Thread(target=collect, daemon=True).start()
    relay = Relay(write)
    observed = []

    def call(method, params, key):
        write(json.dumps(dict(method=method, params=params, id=key)).encode())
        for _ in range(100):
            event = messages.get(timeout=20)
            relay.observe(event)
            if event.get('method') == 'mcpServer/elicitation/request':
                item, = [row for row in relay.snapshot()['pending'] if row['request_id'] == event['id']]
                mode, action = CASES[len(observed)]
                assert item['thread_id'] == target and item['params']['serverName'] == 'fixture'
                assert item['params']['mode'] == mode and item['params']['message'] == 'Isolated sample'
                if mode == 'url':
                    assert item['params']['url'] == URL
                observed.append(item['request_id'])
                reply = {k: item[k] for k in ('epoch', 'thread_id', 'turn_id', 'request_id', 'request_instance')}
                response = {'action': action}
                if (mode, action) == ('form', 'accept'):
                    response['content'] = {'sample': 'fixture-only'}
                relay.respond(dict(reply, response=response))
            elif 'method' not in event and event.get('id') == key:
                assert 'error' not in event, str(event.get('error'))[:350]
                return event['result']
        raise AssertionError(method)

    try:
        call('initialize', {'clientInfo': {'name': 'fixture-client', 'version': '1'},
                            'capabilities': {'experimentalApi': True}}, 1)
        write(b'{"method":"initialized"}')
        target = call('thread/start', {'cwd': str(home), 'ephemeral': True}, 2)['thread']['id']
        result = call('mcpServer/tool/call', {'threadId': target, 'server': 'fixture', 'tool': 'ask', 'arguments': {}}, 3)
        assert len(set(observed)) == len(CASES) and 'received-fixture-only' in str(result)
        print('PASS real app-server, native form and URL consent, accept/decline/cancel, six original responses')
    finally:
        proc.stdin.close()
        proc.wait(timeout=15)


if __name__ == '__main__':
    if sys.argv[1:] == ['--fixture']:
        fixture()
    elif len(sys.argv) == 2:
        folder = tempfile.TemporaryDirectory(prefix='cockdex-form-')
        try:
            verify(Path(sys.argv[1]).resolve(strict=True), Path(folder.name))
        finally:
            for attempt in range(10):
                try:
                    folder.cleanup()
                    break
                except PermissionError:
                    if attempt == 9:
                        raise
                    time.sleep(0.5)
    else:
        print('SKIP supply the absolute path to the bundled Codex engine')
