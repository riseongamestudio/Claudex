"""Exercise actual app HTTP auth boundary with an isolated data directory."""
import http.client
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
from unittest.mock import patch
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
with tempfile.TemporaryDirectory(prefix='cockdex-chat-controls-http-') as temporary:
    with patch.dict(os.environ, {'LOCALAPPDATA': temporary}):
        spec = importlib.util.spec_from_file_location('controls_http_fixture', ROOT / 'app/server.py')
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
    calls = []
    class Service:
        def perform(self, method, body):
            calls.append((method, body))
            return {'thread_id': body['thread_id'], 'fixture': True}
    module.CHAT_CONTROLS = Service()
    server = module.ThreadingHTTPServer(('127.0.0.1', 0), module.Handler)
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    origin = 'http://127.0.0.1:' + str(server.server_port)
    target = str(uuid.uuid4())
    token, csrf = module.CONTROL_AUTH.login(local=True)
    def request(path, body, headers=None):
        connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=5)
        base = {'Origin': origin, 'Cookie': 'monitor_control=' + token,
                'X-Monitor-CSRF': csrf, 'Content-Type': 'application/json'}
        base.update(headers or {})
        try:
            connection.request('POST', '/api/control/chat-controls/' + path, json.dumps(body), base)
            response = connection.getresponse()
            return response.status, json.loads(response.read())
        finally:
            connection.close()
    try:
        for method in ('read', 'models', 'action'):
            assert request(method, {'thread_id': target})[0] == 200
        count = len(calls)
        for headers, expected in [({'Cookie': ''}, 401), ({'X-Monitor-CSRF': ''}, 401),
                                  ({'Origin': 'https://foreign.invalid'}, 403),
                                  ({'Sec-Fetch-Site': 'cross-site'}, 403),
                                  ({'Host': 'foreign.invalid'}, 403)]:
            assert request('action', {'thread_id': target}, headers)[0] == expected
        assert request('action', {'thread_id': target, 'padding': 'x' * (32 * 1024)})[0] == 413
        assert len(calls) == count, 'Rejected HTTP control requests reached dispatch'
        assert request('rpc', {'thread_id': target})[0] == 404
        # A paired remote bearer has the same explicit CSRF requirement.
        remote, remote_csrf = module.CONTROL_AUTH.login(module.CONTROL_AUTH.pairing()['code'])
        assert request('read', {'thread_id': target}, {'Cookie': 'monitor_control=' + remote,
                                                    'X-Monitor-CSRF': remote_csrf})[0] == 200
    finally:
        server.shutdown()
        server.server_close()
        worker.join(3)
print('PASS chat controls HTTP auth, CSRF, origin/host, request cap and exact endpoint allowlist')
