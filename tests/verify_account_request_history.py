"""Exact account projection + real HTTP auth; no native/provider requests."""
import copy
import http.client
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
import time
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
with tempfile.TemporaryDirectory(prefix='cockdex-account-history-') as temporary:
    with patch.dict(os.environ, {'LOCALAPPDATA': temporary}):
        spec = importlib.util.spec_from_file_location('account_history_fixture', ROOT / 'app/server.py')
        app = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(app)
    now = time.time()
    monitor = app.Monitor.__new__(app.Monitor)
    monitor.lock, monitor.start = threading.Lock(), lambda: None
    def row(identifier, key, ago=0):
        return {'id': identifier, 'account_key': key, 'timestamp': now - ago,
                'total_tokens': 50, 'error': identifier == 'fail', 'thread_id': '',
                'account': 'Synthetic', 'model': 'fixture', '_ms': 123, '_order': [1, 2, 3]}
    monitor.requests = [row('a', 'id:a'), row('b', 'id:b'), row('fail', 'id:a', 10),
                        row('older', 'id:a', 90000), row('removed', 'removed')]
    app._EMAILS['map'] = {'a': 'Synthetic A', 'b': 'Synthetic B', 'idle': 'No requests'}
    original = copy.deepcopy(monitor.requests)
    result = monitor.account_requests('id:a', '24h', 0, 1)
    assert [item['id'] for item in result['requests']] == ['a']
    assert result['has_more'] and result['request_total'] == 2
    assert result['stats'] == {'requests': 2, 'tokens': 100, 'errors': 1}
    assert '_ms' not in result['requests'][0] and '_order' not in result['requests'][0]
    assert monitor.account_requests('id:a', '24h', 1, 50)['requests'][0]['id'] == 'fail'
    assert monitor.account_requests('id:a', '2d')['request_total'] == 3
    assert monitor.account_requests('id:idle', '2d')['request_total'] == 0
    assert monitor.account_requests('removed', '2d')['requests'][0]['id'] == 'removed'
    assert monitor.account_requests('a@example.test', '2d') is None
    assert monitor.requests == original
    for key, window, offset, limit in [('', '2d', 0, 50), ('id:a', 'all', 0, 50),
                                        ('id:a', '2d', -1, 50), ('id:a', '2d', 0, 201)]:
        try:
            monitor.account_requests(key, window, offset, limit)
        except ValueError:
            pass
        else:
            raise AssertionError('Invalid account filter admitted')
    app.MONITOR = monitor
    server = app.ThreadingHTTPServer(('127.0.0.1', 0), app.Handler)
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    token, _ = app.CONTROL_AUTH.login(app.CONTROL_AUTH.pairing()['code'])
    def request(query, cookie='', headers=None):
        connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=4)
        values = {'Cookie': cookie}
        values.update(headers or {})
        try:
            connection.request('GET', '/api/account-requests?' + query, headers=values)
            response = connection.getresponse()
            return response.status, json.loads(response.read())
        finally:
            connection.close()
    try:
        assert request('account_key=id%3Aa&window=24h')[1]['request_total'] == 2
        assert request('account_key=id%3Aidle')[0] == 200
        assert request('account_key=unknown')[0] == 404
        for query in ('account_key=id%3Aa&limit=0', 'account_key=id%3Aa&offset=-1',
                      'account_key=id%3Aa&window=all', 'account_key=id%3Aa&email=anything',
                      'account_key=id%3Aa&account_key=id%3Ab'):
            assert request(query)[0] == 400
        assert request('account_key=id%3Aa', headers={'Sec-Fetch-Site': 'cross-site'})[0] == 403
        assert request('account_key=id%3Aa', headers={'Host': 'foreign.invalid'})[0] == 403
        # Simulate a valid remote interface at control_context, keeping auth
        # branch exact. No real LAN socket or private account is needed.
        with patch.object(app.Handler, 'control_context', return_value=(False, '')):
            assert request('account_key=id%3Aa')[0] == 401
        with patch.object(app.Handler, 'control_context', return_value=(False, token)):
            assert request('account_key=id%3Aa', cookie='monitor_control=' + token)[0] == 200
    finally:
        server.shutdown(); server.server_close(); worker.join(3)
print('PASS exact account request history, paging/window/stats, no internal cache fields, auth/origin/host and strict query bounds')
