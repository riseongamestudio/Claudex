"""User image count/history/API and bounded oversized admission; synthetic files only."""
import base64
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import struct
import sys
import tempfile
import threading
import uuid
import zlib
from unittest.mock import patch
from urllib.parse import urlencode

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))


def png(index):
    def chunk(kind, value):
        return struct.pack('>I', len(value)) + kind + value + struct.pack('>I', zlib.crc32(kind + value) & 0xffffffff)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 1, 1, 8, 2, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(bytes([0, index % 256, 80, 120]))) + chunk(b'IEND', b''))


with tempfile.TemporaryDirectory(prefix='cockdex-image-history034-') as temporary, patch.dict(os.environ, {'LOCALAPPDATA': temporary}):
    spec = importlib.util.spec_from_file_location('isolated_image_history034', ROOT / 'app/server.py')
    app = importlib.util.module_from_spec(spec); spec.loader.exec_module(app)
    try:
        root = Path(temporary); target = str(uuid.uuid4()); path = root / ('rollout-' + target + '.jsonl')
        originals = [png(index) for index in range(23)]
        parts = [{'type':'input_image','image_url':'data:image/png;base64,' + base64.b64encode(value).decode()}
                 for value in originals]
        records = [dict(type='response_item',payload={'type':'message','role':'user','content':[
            {'type':'input_text','text':'All23 images'}, *parts,
            {'type':'input_image','image_url':'file:///C:/not-permitted.png'},
            {'type':'input_image','image_url':'https://example.invalid/not-permitted.png'}]}),
            dict(type='response_item',payload={'type':'message','role':'assistant','content':[{'type':'output_text','text':'done'}]})]
        path.write_text(''.join(json.dumps(record) + '\n' for record in records), encoding='utf-8')
        session = app.Session(path,path.stat()); session.read(path.stat())
        assert path.stat().st_size < 8192 and session.timeline[0]['image_count'] == 23
        replay, _, _ = session.history(count=10)
        assert replay.timeline[0]['image_count'] == 23
        monitor = app.Monitor.__new__(app.Monitor)
        monitor.lock, monitor.files = threading.RLock(), {path:session}
        monitor.ensure_selected_session = lambda _: None
        monitor.enrich_source_titles = lambda entries: entries
        assert monitor.chat_message(target,1,session.history_version)['message']['image_count'] == 23
        assert session.user_messages[0]['image_count'] == 23
        for index in range(23):
            assert monitor.chat_image(target,1,index) == ('image/png',originals[index])
        for entry, index in ((1,-1),(1,23),(1,1000000),(2,0)):
            assert monitor.chat_image(target,entry,index) is None
        assert monitor.chat_image(str(uuid.uuid4()),1,12) is None
        with patch.object(app,'MAX_LINE',8):
            assert monitor.chat_image(target,1,12) is None, 'record byte bound remains enforced'

        # Faithful legacyv5 metadata: original source/index intact, retained
        # user counts clipped to12 and the new repair flags absent.
        def legacy_cache(cache, cached, source_path):
            cache.save(cached,source_path.stat())
            location=cache.path(source_path);blob=location.read_bytes()
            length=struct.unpack('<I',blob[40:44])[0]
            metadata=json.loads(blob[44:44+length])
            metadata.pop('complete_user_image_counts',None)
            metadata.pop('oversized_user_image_metadata',None)
            encoded=json.dumps(metadata,ensure_ascii=False,separators=(',',':')).encode()
            payload=struct.pack('<I',len(encoded))+encoded+blob[44+length:]
            location.write_bytes(cache.MAGIC+hashlib.sha256(payload).digest()+payload)
        old=app.Session(path,path.stat());old.read(path.stat())
        for retained in (old.timeline,old.conversation_tail,old.user_messages):
            for value in retained:
                if value.get('kind')=='user':value['image_count']=12
        old_cache=app.SessionCache(root/'cache');legacy_cache(old_cache,old,path)
        cache = app.SessionCache(root/'cache')
        original_history, calls = app.Session.history, []
        def counted(self,*args,**kwargs):
            calls.append((kwargs.get('before'),kwargs.get('count')))
            return original_history(self,*args,**kwargs)
        with patch.object(app.Session,'history',counted):
            restored = cache.load(path,path.stat())
        assert restored is not None and calls == [(1,1)], 'repair only exact suspect indexed user record'
        assert restored.timeline[0]['image_count'] == restored.user_messages[0]['image_count'] == 23
        assert next(entry for entry in restored.conversation_tail if entry['kind']=='user')['image_count'] == 23
        assert list(restored.entry_offsets) == list(old.entry_offsets) and restored.history_version == old.history_version
        assert restored.cache_image_count_upgrade_pending
        cache.save(restored,path.stat())
        assert not restored.cache_image_count_upgrade_pending
        with patch.object(app.Session,'history',side_effect=AssertionError('upgraded cache must stay warm')):
            upgraded = cache.load(path,path.stat())
        assert upgraded.timeline[0]['image_count'] == 23

        # Real Handler path preserves existing local/paired authentication rules.
        class Request:
            headers = {}
            def __init__(self,query,local=False,token='paired'):
                self.path='/api/control/chat-image?'+urlencode(query); self.local,self.token,self.reply=local,token,None
            def control_context(self):return self.local,self.token
            def json(self,status,value):self.reply=(status,value)
            def send_body(self,status,body,mime,**kwargs):self.reply=(status,body,mime,kwargs)
        with patch.object(app,'MONITOR',monitor),patch.object(app.CONTROL_AUTH,'check',side_effect=lambda token:token=='paired'):
            for index in (12,22):
                request=Request({'id':target,'entry':1,'image':index});app.Handler.do_GET(request)
                assert request.reply[:3] == (200,originals[index],'image/png')
            for query,status in [({'id':target,'entry':1,'image':23},404),
                                 ({'id':target,'entry':1,'image':12,'path':'C:/private'},404)]:
                request=Request(query);app.Handler.do_GET(request);assert request.reply[0]==status
            request=Request({'id':target,'entry':1,'image':12},token='revoked');app.Handler.do_GET(request)
            assert request.reply[0]==401
        receipt={'status':'PASS_USER_IMAGE_HISTORY_REGRESSION','images':23,'png_bytes_total':sum(map(len,originals)),
            'source_record_bytes':path.stat().st_size,'legacy_cached_count':12,'candidate_count':23,
            'exact_api_image_ordinals':[12,22],'cached_metadata_replay_calls':calls,
            'cache_offset_version_preserved':True,'native_engine_started':False,'media_decoding_performed':False}

        # Realistic aggregate byte size: valid PNG encoding, never decoded/rendered.
        def large_png():
            def chunk(kind,value):
                return struct.pack('>I',len(value))+kind+value+struct.pack('>I',zlib.crc32(kind+value)&0xffffffff)
            scanlines=b''.join(b'\0'+os.urandom(160*3) for _ in range(160))
            return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',160,160,8,2,0,0,0))+chunk(b'IDAT',zlib.compress(scanlines))+chunk(b'IEND',b'')
        big_originals=[large_png() for _ in range(23)]
        big_parts=[{'type':'input_image','image_url':'data:image/png;base64,'+base64.b64encode(value).decode()} for value in big_originals]
        big_id=str(uuid.uuid4());big_path=root/('rollout-'+big_id+'.jsonl')
        big_row={'type':'response_item','payload':{'type':'message','role':'user','content':[{'type':'input_text','text':'LARGE_IMAGE_NEEDLE'},*big_parts]}}
        big_raw=(json.dumps(big_row)+'\n').encode()
        from user_image_records import MAX_USER_IMAGE_RECORD, read_user_image_record
        assert app.MAX_LINE<len(big_raw)<MAX_USER_IMAGE_RECORD
        big_path.write_bytes(big_raw)
        big=app.Session(big_path,big_path.stat());big.read(big_path.stat())
        assert big.entries_seen==1 and big.skipped==0 and big.timeline[0]['image_count']==23
        assert big.history(count=1)[0].timeline[0]['image_count']==23
        monitor.files={big_path:big};monitor.search_proof_root=root/'empty-proofs'
        assert monitor.chat_message(big_id,1,big.history_version)['message']['image_count']==23
        assert monitor.chat_search(big_id,'LARGE_IMAGE_NEEDLE')['total']==1
        assert monitor.chat_image(big_id,1,12)==('image/png',big_originals[12])
        assert monitor.chat_image(big_id,1,22)==('image/png',big_originals[22])

        # Old033 consumed the full oversized line but emitted no indexed item.
        # Construct that exact v5 boundary, rather than importing an old server.
        with patch.object(app,'MONITOR',monitor),patch.object(app.CONTROL_AUTH,'check',side_effect=lambda token:token=='paired'):
            for index in (12,22):
                request=Request({'id':big_id,'entry':1,'image':index});app.Handler.do_GET(request)
                assert request.reply[:3]==(200,big_originals[index],'image/png')
        old_big=app.Session(big_path,big_path.stat())
        old_big.offset=big_path.stat().st_size;old_big.skipped=1;old_big.caught_up=True
        assert old_big.entries_seen==0
        old_big_cache=app.SessionCache(root/'old-big-cache');legacy_cache(old_big_cache,old_big,big_path)
        new_big_cache=app.SessionCache(root/'old-big-cache')
        assert new_big_cache.load(big_path,big_path.stat()) is None, 'old skipped checkpoint must not keep missing image ordinal'
        reindexed=app.Session(big_path,big_path.stat());reindexed.read(big_path.stat())
        assert reindexed.history_version!=old_big.history_version and reindexed.entries_seen==1
        monitor.files={big_path:reindexed}
        try:monitor.chat_search_context(big_id,1,old_big.history_version)
        except app.ControlError as error:assert error.status==409
        else:raise AssertionError('Old search/history generation admitted after newly indexed image message')
        new_big_cache.save(reindexed,big_path.stat())
        with patch.object(app.Session,'read',side_effect=AssertionError('new cache must not replay full source')):
            warm=new_big_cache.load(big_path,big_path.stat())
        assert warm is not None and warm.timeline[0]['image_count']==23

        # Wider bytes belong only to exact complete user-image records.
        def helper(value):
            raw=(json.dumps(value)+'\n').encode();return read_user_image_record(io.BytesIO(raw),0,len(raw))
        for payload in ({**big_row['payload'],'role':'assistant'}, {**big_row['payload'],'channel':'analysis'},
                        {**big_row['payload'],'type':'function_call_output'},
                        {**big_row['payload'],'content':[{'type':'input_text','text':'x'*(app.MAX_LINE+1)}]},
                        {**big_row['payload'],'content':[{'type':'input_image','image_url':'file:///C:/private'}]},
                        {**big_row['payload'],'content':[{'type':'input_image','image_url':'https://example.invalid/image.png'}]}):
            assert helper({'type':'response_item','payload':payload}) is None
        assert helper({**big_row,'type':'event_msg'}) is None
        assert read_user_image_record(io.BytesIO(big_raw[:-1]),0) is None
        duplicate=big_raw.replace(b'"role": "user"',b'"role": "assistant", "role": "user"',1)
        assert read_user_image_record(io.BytesIO(duplicate),0,len(duplicate)) is None
        invalid_utf8=big_raw.replace(b'LARGE_IMAGE_NEEDLE',b'INVALID_\xff_TEXT',1)
        assert read_user_image_record(io.BytesIO(invalid_utf8),0,len(invalid_utf8)) is None
        nonfinite=big_raw.replace(b'"type": "response_item"',b'"untrusted": NaN, "type": "response_item"',1)
        assert read_user_image_record(io.BytesIO(nonfinite),0,len(nonfinite)) is None
        malformed=big_raw[:-2]+b',}\n' 
        assert read_user_image_record(io.BytesIO(malformed),0,len(malformed)) is None
        import user_image_records as user_records
        with patch.object(user_records,'MAX_USER_IMAGE_RECORD',len(big_raw)-1):
            assert read_user_image_record(io.BytesIO(big_raw),0,len(big_raw)) is None
        ordinary_id=str(uuid.uuid4());ordinary_path=root/('rollout-'+ordinary_id+'.jsonl')
        ordinary_path.write_text(json.dumps({'type':'response_item','payload':{'type':'message','role':'assistant',
            'content':[{'type':'output_text','text':'x'*(app.MAX_LINE+100)}]}})+'\n',encoding='utf-8')
        ordinary=app.Session(ordinary_path,ordinary_path.stat());ordinary.read(ordinary_path.stat())
        assert ordinary.entries_seen==0 and ordinary.skipped==1
        receipt.update(large_record_bytes=len(big_raw),large_images=23,large_parser_history_full_search=True,
            large_exact_image_ordinals=[12,22],old_skipped_cache_invalidated=True,
            reindex_changes_history_version=True,new_cache_warm=True,ordinary_record_cap_unchanged=True)
    finally:
        app.NOTIFIER.close()
print(json.dumps(receipt))
