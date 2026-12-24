"""Watch settings use existing paired auth/CSRF; no thread send or model invocation."""
import http.client
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
from unittest.mock import patch

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/'app'))
with tempfile.TemporaryDirectory(prefix='cockdex-watch-http-') as folder:
    with patch.dict(os.environ,{'LOCALAPPDATA':folder}):
        spec=importlib.util.spec_from_file_location('watch_http_fixture',ROOT/'app/server.py')
        app=importlib.util.module_from_spec(spec);spec.loader.exec_module(app)
    token,csrf=app.CONTROL_AUTH.login(local=True)
    server=app.ThreadingHTTPServer(('127.0.0.1',0),app.Handler)
    worker=threading.Thread(target=server.serve_forever,daemon=True);worker.start()
    def request(body=None,authorized=True):
        conn=http.client.HTTPConnection('127.0.0.1',server.server_port,timeout=3)
        headers={'Cookie':'monitor_control='+token,'Content-Type':'application/json'}
        if body is not None:headers['Origin']='http://127.0.0.1:'+str(server.server_port)
        if authorized:headers['X-Monitor-CSRF']=csrf
        try:
            conn.request('POST' if body is not None else 'GET','/api/control/watchdog',
                         body=json.dumps(body) if body is not None else None,headers=headers)
            result=conn.getresponse();return result.status,json.loads(result.read())
        finally:conn.close()
    try:
        assert request()[1]['enabled'] is True
        assert request({'enabled':False})[1]['enabled'] is False
        assert request({'enabled':True},False)[0]==401
        assert request({'enabled':'true'})[0]==400
        assert request({'enabled':True,'thread_id':'any'})[0]==400
        assert request({'enabled':True})[1]['enabled'] is True
        assert not request()[1]['running']  # HTTP reads never launch a worker.
        assert request()[1]['operations']=={}
    finally:
        server.shutdown();server.server_close();worker.join(3)
        app.NOTIFIER.close();app.WATCHDOG.stop()
print('PASS authenticated watch settings, CSRF/write schema, persisted toggle and no worker launch or dispatch on reads')
