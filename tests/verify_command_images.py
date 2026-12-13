"""Expanded commands serve exact embedded originals, never current image files."""
import base64
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
from types import SimpleNamespace
from unittest.mock import patch
from urllib.parse import urlencode
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))

with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, {'LOCALAPPDATA': folder}):
    spec = importlib.util.spec_from_file_location('command_image_server_test', ROOT / 'app/server.py')
    m = importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
    try:
        root = Path(folder)
        data = base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jZAAAAABJRU5ErkJggg==')
        part = {'type':'input_image','image_url':'data:image/png;base64,'+base64.b64encode(data).decode()}
        original = root / 'original.png';original.write_bytes(data)
        script = 'const r=await tools.view_image('+json.dumps({'path':str(original)})+');image(r.image_url);'
        def fixture(output, arguments=script, output_type='function_call_output', name='functions.exec'):
            tid = str(uuid.uuid4());path = root / ('rollout-'+tid+'.jsonl')
            rows = [dict(type='session_meta',payload={'id':tid,'cwd':folder,'originator':'codex-tui'}),
                    dict(type='response_item',payload={'type':'function_call','name':name,'call_id':'view-original','arguments':arguments}),
                    dict(type='response_item',payload={'type':output_type,'call_id':'view-original','output':output})]
            path.write_text(''.join(json.dumps({'timestamp':'2026-12-13T05:00:00Z',**row})+'\n' for row in rows),encoding='utf-8')
            session = m.Session(path,path.stat());session.read(path.stat())
            monitor = m.Monitor.__new__(m.Monitor);monitor.lock=threading.RLock();monitor.lock_ids=set();monitor.files={path:session};monitor.ensure_selected_session=lambda _:None
            return tid,path,session,monitor

        tid,path,session,monitor = fixture([{'type':'input_text','text':'Image displayed'},part])
        call = monitor.full_call(tid,'view-original')['call']
        assert call['call_image_count'] == 1 and call['call_image_entry'] == session.entries_seen
        assert monitor.call_image(tid,'view-original',0) == ('image/png',data)
        original.write_text('overwritten current file')
        assert monitor.call_image(tid,'view-original',0) == ('image/png',data)
        original.unlink()
        assert monitor.call_image(tid,'view-original',0) == ('image/png',data), 'original output survives referenced-file deletion'
        assert monitor.call_image(str(uuid.uuid4()),'view-original',0) is None
        for call_id,index in [('unknown',0),('view-original',-1),('view-original',1),(str(original),0)]:
            assert monitor.call_image(tid,call_id,index) is None
        assert m.Monitor._call_image_parts(session,call['call_image_entry'],'foreign-call') == []
        assert m.Monitor._call_image_parts(session,1,'view-original') == []
        assert m.Monitor._call_image_parts(session,True,'view-original') == []

        # No silently clipped multiplicity, including HTTP ordinals above 99.
        many_tid,_,_,many = fixture([part]*101)
        assert len(m.message_images([part]*101)) == 101
        assert len(m.message_images([part]*101, max_images=3)) == 3
        assert many.full_call(many_tid,'view-original')['call']['call_image_count'] == 101
        assert many.call_image(many_tid,'view-original',100) == ('image/png',data)
        generic_tid,_,_,generic = fixture([part],arguments='opaque arguments',output_type='custom_tool_call_output',name='unclassified_tool')
        assert generic.full_call(generic_tid,'view-original')['call']['call_image_count'] == 1
        for output in ['Image displayed',[],{'content':[part]},[{'type':'input_image','image_url':'https://example.test/image.png'}]]:
            no_tid,_,_,no = fixture(output)
            assert no.full_call(no_tid,'view-original')['call']['call_image_count'] == 0
            assert no.call_image(no_tid,'view-original',0) is None, 'static argument/path is never a fallback'

        for mime,value in [('image/png','%%%'),('image/png',base64.b64encode(b'private text').decode()),('image/jpeg',base64.b64encode(data).decode()),('image/svg+xml',base64.b64encode(b'<svg/>').decode())]:
            bad_tid,_,_,bad = fixture([{'type':'input_image','image_url':'data:'+mime+';base64,'+value}])
            assert bad.call_image(bad_tid,'view-original',0) is None
        assert m.MAX_CALL_IMAGE_BYTES == 20*1024*1024 and m.MAX_CALL_IMAGE_RECORD == 64*1024*1024
        with patch.object(m,'MAX_CALL_IMAGE_BYTES',len(data)):
            assert monitor.call_image(tid,'view-original',0) == ('image/png',data)
        with patch.object(m,'MAX_CALL_IMAGE_BYTES',len(data)-1):
            assert monitor.call_image(tid,'view-original',0) is None
        with patch.object(m,'MAX_CALL_IMAGE_RECORD',8):
            assert monitor.full_call(tid,'view-original')['call']['call_image_count'] == 0
            assert monitor.call_image(tid,'view-original',0) is None

        # Opaque >MAX_LINE outputs retain index binding; expansion reads originals
        # even without cached image counts or an image-specific command action.
        big_tid,_,big_session,big = fixture([{'type':'input_text','text':'x'*(m.MAX_LINE+100)},part],arguments='opaque',name='unclassified_tool')
        assert any(entry['kind']=='tool_output' for entry in big_session.timeline)
        assert big.full_call(big_tid,'view-original')['call']['call_image_count'] == 1
        assert big.call_image(big_tid,'view-original',0) == ('image/png',data)
        with patch.object(m,'MAX_CALL_IMAGE_RECORD',m.MAX_LINE):
            assert big.call_image(big_tid,'view-original',0) is None

        def raw_parts(value):
            raw_path=root/'raw.jsonl';raw_path.write_text(json.dumps(value)+'\n',encoding='utf-8');stat=raw_path.stat()
            raw=SimpleNamespace(path=raw_path,identity=(stat.st_dev,stat.st_ino),offset=stat.st_size,mtime=stat.st_mtime,entry_offsets=[0])
            return m.Monitor._call_image_parts(raw,1,'view-original')
        assert raw_parts([]) == []
        assert raw_parts({'type':'event_msg','payload':{'type':'function_call_output','call_id':'view-original','output':[part]}}) == []
        assert raw_parts({'type':'response_item','payload':{'type':'function_call_output','call_id':'foreign','output':[part]}}) == []
        assert raw_parts({'type':'response_item','payload':{'type':'message','call_id':'view-original','output':[part]}}) == []

        class Request:
            def __init__(self,query,token='paired',cross_site=False,origin=False):
                self.path='/api/control/call-image?'+urlencode(query);self.token=token;self.cross_site=cross_site;self.reply=None;self.headers={'Origin':'http://localhost'} if origin else {};self.write=None
            def control_context(self,write=False):
                self.write=write
                if self.cross_site:raise m.ControlError('Cross-site request',403)
                return True,self.token
            def json(self,status,value):self.reply=(status,value)
            def send_body(self,status,body,mime,**kwargs):self.reply=(status,body,mime,kwargs)
        query={'id':tid,'call_id':'view-original','image':'0'}
        with patch.object(m,'MONITOR',monitor),patch.object(m.CONTROL_AUTH,'check',side_effect=lambda token:token=='paired'):
            request=Request(query,origin=True);m.Handler.do_GET(request);assert request.reply[0:3]==(200,data,'image/png');assert request.reply[3]['cache_control']=='private, no-store';assert request.write is True
            request=Request(query,token='revoked');m.Handler.do_GET(request);assert request.reply[0]==401, 'local requests still require paired auth'
            request=Request(query,cross_site=True);m.Handler.do_GET(request);assert request.reply[0]==403
            for invalid in [{**query,'path':str(original)},{**query,'image':'-1'},{**query,'image':'100000000'},{**query,'id':'../outside'},{**query,'call_id':'unknown'},list(query.items())+[('image','1')]]:
                request=Request(invalid);m.Handler.do_GET(request);assert request.reply[0]==404
            with patch.object(m,'MONITOR',many):
                request=Request({'id':many_tid,'call_id':'view-original','image':'100'});m.Handler.do_GET(request);assert request.reply[0:3]==(200,data,'image/png')
        print('PASS command images: immutable embedded originals; all 101 images; oversized indexed outputs; no filesystem/JS fallback; MIME/base64/signature/20MiB+64MiB bounds; exact session/call; auth/origin/query checks')
    finally:
        m.NOTIFIER.close()
