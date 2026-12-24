"""Loopback fixture for the preview. No access to real chat state."""
import json, uuid, threading, secrets
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

def launch(root, target, android=False):
    token = secrets.token_hex(32)
    epoch = str(uuid.uuid4())
    seen = []
    uploads = {}
    class Handler(BaseHTTPRequestHandler):
        goal = 'blocked'
        status = 'idle'
        model = 'fixture'
        effort = 'high'
        def log_message(self,*args): pass
        def do_GET(self):
            assert self.path=='/v1/pending' and self.headers['Authorization']=='Bearer '+token
            payload=json.dumps(dict(epoch=epoch,alive=True,pending=[],async_questions=True,supports_lossless_async_questions=True)).encode()
            self.send_response(200)
            self.send_header('Content-Length',str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
        def do_POST(self):
            assert self.headers['Authorization'] == 'Bearer '+token
            assert self.headers['X-Relay-CSRF'] == token
            body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            assert body['epoch'] == epoch
            if self.path == '/v1/upload':
                upload = body['upload']
                diagnostic=json.dumps(dict(event='upload_request', action=body.get('action','chunk'), upload=upload, offset=body.get('offset'), final=body.get('final')), ensure_ascii=True)
                print(diagnostic, flush=True)
                # Keep fixture upload diagnostics out of the parent stdout
                # pipe as well.  A long upload must never block the relay
                # because the harness only consumes its pairing line.
                with (root/'relay-upload.log').open('a',encoding='utf8') as diag:
                    diag.write(diagnostic+'\n')
                if body.get('action') == 'upload_status':
                    out = dict(upload=upload, offset=uploads.get(upload, 0), final=False)
                    if upload not in uploads: out['missing'] = True
                else:
                    import base64
                    end = int(body['offset']) + len(base64.b64decode(body['data']))
                    uploads[upload] = end
                    out = dict(upload=upload, offset=end, final=bool(body['final']))
                payload=json.dumps(out).encode()
                self.send_response(200);self.send_header('Content-Length',str(len(payload)));self.end_headers();self.wfile.write(payload);return
            if self.path=='/v1/question/respond':
                req=body['request']
                assert req['thread_id']==target and req['turn_id']=='qa-turn'
                key=json.dumps(['request_user_input_async','qa-item',0],separators=(',',':'))
                assert body['response']==dict(answers={key:dict(answers=['Second'])})
                assert not any(path==self.path for _,path in seen)
                seen.append((key,self.path))
                reply=[dict(questionItemId=key,question='Fixture question',answer='Second')]
                text='<send_user_message_question_reply>\n'+json.dumps(reply)+'\n</send_user_message_question_reply>'
                with (root/'sessions'/f'rollout-{target}.jsonl').open('a',encoding='utf8') as log:
                    log.write(json.dumps(dict(type='event_msg',payload=dict(type='user_message',message=text)))+'\n')
                payload=json.dumps(dict(epoch=epoch,thread_id=target,submitted=True)).encode()
                self.send_response(200)
                self.send_header('Content-Length',str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
                return
            tid = body['thread_id']
            out = dict(thread_id=tid, epoch=epoch)
            if self.path == '/v1/receipt' or body.get('action') == 'receipt':
                # Receipt reconciliation is a read-only operation.  A fixture
                # that returns only the generic accepted envelope leaves the
                # phone's durable ledger marked uncertain and correctly blocks
                # the next send.  Return the explicit receipt contract.
                op = body['operation_id']
                assert str(uuid.UUID(op)) == op and tid == target
                out.update(operation_id=op, receipt='accepted', state='accepted')
            elif self.path == '/v1/chat-controls/read':
                if not android and tid != target:
                    self.send_error(503)
                    return
                out.update(status=dict(type=self.status),goal=dict(threadId=tid,status=self.goal,objective='Kiểm thử'),model=self.model,effort=self.effort)
            elif self.path == '/v1/chat-controls/models':
                out.update(models=[dict(name='Fixture',model='fixture',efforts=[dict(value='medium')])])
            else:
                op = body['operation_id']
                assert str(uuid.UUID(op))==op and tid==target
                assert all(item[0]!=op for item in seen)
                seen.append((op,body.get('action',self.path)))
                out.update(operation_id=op,state='accepted')
                if self.path == '/v1/message':
                    assert body['resume_goal'] is False and 'effort' not in body and 'model' not in body
                    if body['text']=='lost': return
                    if android:
                        assert body['text'].endswith('ANDROID_QA_SEND\nSECOND_LINE') and not body['images']
                        if 'qa_fixture.bin' in body['text']:
                            from pathlib import Path
                            path=next(line.split(': ',1)[1] for line in body['text'].splitlines() if line.startswith('## qa_fixture.bin: '))
                            assert Path(path).read_bytes()==b'ANDROID_FIXTURE_FILE\n'*50000
                        # Simulate the Desktop's durable echo, so phone history must
                        # converge from polling rather than an optimistic UI row.
                        with (root/'sessions'/f'rollout-{target}.jsonl').open('a',encoding='utf8') as log:
                            log.write(json.dumps(dict(type='response_item',timestamp='2026-12-16T00:00:00Z',payload=dict(type='message',role='user',content=[dict(type='input_text',text=body['text'])])))+'\n')
                    else:
                        assert body['text'].endswith('# Response annotations:\n<response-annotations>\n[{"text":"second","annotation":"Answer 0"},{"text":"secondx","annotation":"Answer 1"}]\n</response-annotations>\n\n## My request:\nXin chào'), body.keys()
                        assert str(root/"Ghi chú.txt") in body['text']
                        assert len(body['images'])==1 and body['images'][0].startswith('data:image/png;base64,')
                    Handler.status='active'
                    out.update(accepted=True)
                elif self.path == '/v1/interrupt':
                    assert self.status=='active'
                    Handler.status='idle'
                    out.update(accepted=True)
                else:
                    assert self.path=='/v1/chat-controls/action' and body['user_action'] is True
                    if body['action']=='goal_set':
                        assert 'objective' not in body and 'token_budget' not in body
                        Handler.goal=body['status']
                    elif body['action']=='configure':
                        assert body['model']=='fixture'
                        Handler.effort=body['effort']
                    else: assert body['action']=='compact'
            payload=json.dumps(out).encode()
            self.send_response(200)
            self.send_header("Content-Length",str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
    server=ThreadingHTTPServer(('127.0.0.1',0),Handler)
    registry=root/'desktop-relay'
    registry.mkdir()
    (registry/'active.json').write_text(json.dumps(dict(schemaVersion=1,url=f'http://127.0.0.1:{server.server_port}',token=token,epoch=epoch)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    return server, seen
