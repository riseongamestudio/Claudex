"""Real ephemeral app-server, isolated loopback model fixture. Deny every request."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from desktop_relay import Relay

CASES = ['fileChange', 'permissions', 'commandExecution']


def tool_call(name, args):
    return {'type': 'function_call', 'name': name, 'arguments': json.dumps(args)}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        assert not self.headers.get('Authorization')
        size = int(self.headers['Content-Length'])
        assert 0 < size <= 8 * 1024 * 1024
        body = json.loads(self.rfile.read(size))
        if not self.path.endswith('/responses'):
            self.send_error(404)
            return
        n = self.server.count
        self.server.count += 1
        if n:
            self.server.outputs.append(body['input'][-1])
        if n < len(self.server.calls):
            item = dict(self.server.calls[n], call_id=f'call_{n}', id=f'fc_{n}', status='completed')
        else:
            item = {'type':'message', 'id':'msg_end', 'status':'completed', 'role':'assistant',
                    'phase':'final_answer', 'content':[{'type':'output_text','text':'Fixture finished','annotations':[]}]}
        response = {'id':f'resp_{n}', 'object':'response', 'created_at':int(time.time()), 'model':'fixture',
                    'status':'completed', 'output':[item], 'usage':{'input_tokens':10,'output_tokens':5,'total_tokens':15}}
        events = [{'type':'response.created','response':dict(response,status='in_progress',output=[])},
                  {'type':'response.output_item.added','output_index':0,'item':dict(item,status='in_progress')},
                  {'type':'response.output_item.done','output_index':0,'item':item},
                  {'type':'response.completed','response':response}]
        self.send_response(200)
        self.send_header('Content-Type','text/event-stream')
        self.end_headers()
        for event in events:
            self.wfile.write(('event: '+event['type']+'\ndata: '+json.dumps(event)+'\n\n').encode())
            self.wfile.flush()


def verify(engine, folder, provider):
    home, cwd = folder / 'home', folder / 'workspace'
    home.mkdir()
    cwd.mkdir()
    provider.count = 0
    provider.outputs = []
    provider.calls = [
        {'type': 'custom_tool_call', 'name': 'apply_patch',
         'input': '*** Begin Patch\n*** Add File: fixture.txt\n+sample\n*** End Patch'},
        tool_call('request_permissions', {'permissions': {'network': {'enabled': True}},
                                          'justification': 'Isolated denial fixture'}),
        # Cancelling this request ends the turn, so issue it last.
        tool_call('exec_command', {'cmd': 'Write-Output fixture-only',
                                   'sandbox_permissions': 'require_escalated',
                                   'justification': 'Isolated cancellation fixture'})]
    env = {k: os.environ[k] for k in ('PATH','SystemRoot','TEMP','TMP','LOCALAPPDATA','WINDIR','COMSPEC') if k in os.environ}
    env.update(CODEX_HOME=str(home), HOME=str(home), USERPROFILE=str(home), GIT_ALLOW_PROTOCOL='file')
    (home/'config.toml').write_text('model="gpt-6.1-sol"\nmodel_provider="fixture"\n'
        'approval_policy="on-request"\nsandbox_mode="read-only"\n'
        '[features]\nrequest_permissions_tool=true\n'
        '[model_providers.fixture]\nname="Loopback fixture"\nwire_api="responses"\n'
        'requires_openai_auth=false\nsupports_websockets=false\n'
        f'base_url="http://127.0.0.1:{provider.server_port}/v1"\n', encoding='utf-8')
    proc = subprocess.Popen([str(engine),'app-server'], env=env, cwd=cwd, stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    messages = queue.Queue()
    def collect():
        for line in proc.stdout:
            messages.put(json.loads(line))
    threading.Thread(target=collect,daemon=True).start()

    def write(raw):
        proc.stdin.write(raw.rstrip()+b'\n')
        proc.stdin.flush()

    relay = Relay(write)
    received, resolved = [], []
    def receive():
        row = messages.get(timeout=30)
        relay.observe(row)
        return row

    def call(key, method, params):
        write(json.dumps(dict(method=method,params=params,id=key)).encode())
        for _ in range(200):
            row = receive()
            if 'method' not in row and row.get('id') == key:
                assert 'error' not in row, row.get('error')
                return row['result']
        raise AssertionError(method)
    try:
        call(1,'initialize',{'clientInfo':{'name':'cockdex-fixture','version':'1'},'capabilities':{'experimentalApi':True}})
        write(b'{"method":"initialized"}')
        thread = call(2,'thread/start',{'cwd':str(cwd),'ephemeral':True,'approvalPolicy':'on-request',
                                        'sandbox':'read-only','modelProvider':'fixture'})['thread']['id']
        turn = call(3,'turn/start',{'threadId':thread,'input':[{'type':'text','text':'Fixture only'}]})['turn']['id']
        for _ in range(500):
            row = receive()
            method = row.get('method','')
            if method.endswith('/requestApproval'):
                assert method == f'item/{CASES[len(received)]}/requestApproval'
                request, = [r for r in relay.snapshot()['pending'] if r['request_id'] == row['id']]
                assert request['thread_id'] == thread and request['turn_id'] == turn
                received.append((row['id'], method))
                reply = {k:request[k] for k in ('epoch','thread_id','turn_id','request_id','request_instance')}
                if method == 'item/permissions/requestApproval':
                    assert request['params']['permissions']['network']['enabled'] is True
                    response = {'permissions': {}, 'scope': 'turn'}
                elif method == 'item/commandExecution/requestApproval':
                    assert 'cancel' in request['params']['availableDecisions']
                    response = {'decision': 'cancel'}
                else:
                    assert request['item']['changes']
                    response = {'decision': 'decline'}
                receipt = relay.respond(dict(reply, response=response))
                assert receipt['submitted'] and receipt['request_id'] == row['id']
            elif method == 'serverRequest/resolved':
                resolved.append(row['params']['requestId'])
            elif method == 'turn/completed':
                assert row['params']['turn']['id'] == turn
                assert row['params']['turn']['status'] == 'interrupted'
                break
        else:
            raise AssertionError('No completion')
        assert not (cwd/'fixture.txt').exists()
        assert [m for _,m in received] == [f'item/{c}/requestApproval' for c in CASES], (received,resolved)
        assert resolved == [i for i,_ in received], resolved
        assert not relay.snapshot()['pending']
        patch, network = provider.outputs
        assert patch['call_id'] == 'call_0' and 'rejected' in patch['output']
        assert network['call_id'] == 'call_1'
        assert json.loads(network['output'])['permissions']['network'] is None
        print('PASS native file declined, network denied, command cancelled, all request IDs resolved')
    finally:
        proc.stdin.close()
        proc.wait(timeout=15)


if __name__ == '__main__':
    if len(sys.argv) != 2:
        sys.exit('Supply the bundled Codex executable path')
    with tempfile.TemporaryDirectory(prefix='cockdex-approval-') as directory, ThreadingHTTPServer(('127.0.0.1',0), Handler) as provider:
        threading.Thread(target=provider.serve_forever,daemon=True).start()
        try:
            verify(Path(sys.argv[1]).resolve(strict=True), Path(directory), provider)
        finally:
            provider.shutdown()
