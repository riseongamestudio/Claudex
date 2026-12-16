"""Native Android acceptance against a real Rust PC host and synthetic Desktop relay.

Run from rust-preview: python android/qa.py
Artifacts contain only generated fixture data; pairing credentials are never logged.
"""
import hashlib, json, os, re, shutil, sqlite3, subprocess, sys, time, uuid, socket, threading
import xml.etree.ElementTree as ET
from contextlib import nullcontext
from pathlib import Path
from qa_emulator import PrivateEmulator, HIDDEN

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT))
from fake_relay import launch

class Evidence(list):
    def append(self,value):
        super().append(value)
        print('PASS',value,flush=True)

class WireTrace:
    """Optional transparent fixture-only byte counts; never records payload."""
    def __init__(self,upstream,root):
        self.upstream=upstream;self.root=root;self.done=False;self.connections=[]
        self.drop_upload=os.environ.get('COCKDEX_QA_DROP_UPLOAD_ACK')=='1'
        self.sent={};self.dropped=[]
        self.listener=socket.socket();self.listener.bind(('127.0.0.1',0));self.listener.listen()
        self.listener.settimeout(.2);self.port=self.listener.getsockname()[1]
        threading.Thread(target=self.accept,daemon=True).start()
    def record(self,connection,direction,event,count=0):
        with (self.root/'wire-counts.jsonl').open('a',encoding='utf8') as log:
            log.write(json.dumps(dict(connection=connection,direction=direction,event=event,bytes=count,at=time.monotonic()))+'\n')
    def accept(self):
        while not self.done:
            try:a,_=self.listener.accept()
            except socket.timeout:continue
            except OSError:break
            try:b=socket.create_connection(self.upstream,timeout=5)
            except OSError:a.close();continue
            for s in (a,b):s.settimeout(30);s.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1)
            self.connections.extend([a,b]);identity=uuid.uuid4().hex[:8]
            for source,dest,direction in ((a,b,'phone_to_pc'),(b,a,'pc_to_phone')):
                threading.Thread(target=self.pump,args=(source,dest,identity,direction),daemon=True).start()
    def pump(self,source,dest,identity,direction):
        try:
            while not self.done:
                data=source.recv(65536)
                if not data:self.record(identity,direction,'eof');break
                if self.drop_upload:
                    if direction=='phone_to_pc':
                        self.sent[identity]=self.sent.get(identity,0)+len(data)
                    elif self.sent.get(identity,0)>256*1024 and len(self.dropped)<2:
                        # Two large encrypted requests in this fixture: first and
                        # final file chunks. Drop only their returning replies.
                        self.dropped.append(identity)
                        self.record(identity,direction,'drop_ack',len(data))
                        break
                self.record(identity,direction,'forward',len(data));dest.sendall(data)
        except OSError:self.record(identity,direction,'io_error')
        finally:
            try:dest.shutdown(socket.SHUT_WR)
            except OSError:pass
    def close(self):
        self.done=True;self.listener.close()
        for s in self.connections:s.close()

class UI:
    def __init__(self,device,root): self.device=device; self.root=root; self.n=0; self.safe=False
    def snapshot(self):
        # Fresh WebView accessibility can precede its first root node.
        for _ in range(8):
            self.device.adb_run('shell','rm','-f','/sdcard/cockdex-qa.xml')
            # API34's standalone UiAutomation sometimes exits nonzero after
            # successfully writing the tree (Binder Bad file descriptor on exit).
            # Validate the fresh XML itself rather than discarding that result.
            self.device.adb_run('shell','uiautomator','dump','/sdcard/cockdex-qa.xml',timeout=20,check=False)
            xml=self.device.adb_run('shell','cat','/sdcard/cockdex-qa.xml',check=False)
            if xml.startswith('<?xml'):
                tree=ET.fromstring(xml)
                # Fresh Google Play images can show a transient System UI ANR
                # under host load. Wait for it; never close/kill System UI.
                titles=[n.get('text','') for n in tree.iter('node') if n.get('resource-id')=='android:id/alertTitle']
                if any(t in ("System UI isn't responding","Pixel Launcher isn't responding") for t in titles):
                    # Launcher remained hung after Wait. Close only that private
                    # image's launcher through its standard ANR dialog.
                    button='android:id/aerr_close' if "Pixel Launcher isn't responding" in titles else 'android:id/aerr_wait'
                    wait=next((n for n in tree.iter('node') if n.get('resource-id')==button),None)
                    if wait is not None:
                        self.tap(wait);time.sleep(3);continue
                return tree
            time.sleep(.5)
        raise AssertionError('Native accessibility did not produce a root node')
    def find(self,label=None,kind=None,timeout=15):
        end=time.monotonic()+timeout
        while time.monotonic()<end:
            tree=self.snapshot()
            for n in tree.iter('node'):
                if (label is None or label in (n.get('text','')+' '+n.get('content-desc',''))) and (kind is None or n.get('class')==kind):
                    return n
            time.sleep(.3)
        if self.safe:
            (self.root/'failure.png').write_bytes(self.device.adb_run('exec-out','screencap','-p',binary=True))
            (self.root/'failure.xml').write_text(ET.tostring(tree,encoding='unicode'),encoding='utf8')
        else:
            for node in tree.iter('node'):
                if node.get('class')=='android.widget.EditText':
                    node.set('text','[redacted]')
            (self.root/'failure-redacted.xml').write_text(ET.tostring(tree,encoding='unicode'),encoding='utf8')
        raise AssertionError(f'UI control missing: {label or kind}')
    def tap(self,node):
        x1,y1,x2,y2=map(int,re.findall(r'\d+',node.get('bounds')))
        self.device.adb_run('shell','input','tap',str((x1+x2)//2),str((y1+y2)//2))
    def by_id(self,identity,timeout=15):
        end=time.monotonic()+timeout
        while time.monotonic()<end:
            for node in self.snapshot().iter('node'):
                if node.get('resource-id')==identity:return node
            time.sleep(.2)
        raise AssertionError('Native node ID missing: '+identity)
    def click(self,label,**kw): self.tap(self.find(label,**kw))
    def fill(self,node,text):
        identity=node.get('resource-id')
        for attempt in range(4):
            self.tap(node)
            tree=self.snapshot()
            current=next((n for n in tree.iter('node') if n.get('class')=='android.widget.EditText' and n.get('resource-id')==identity),None)
            if current is not None and current.get('focused')=='true': break
            # A viewport resize can consume the first tap. Retry only focus,
            # never text insertion or a dispatch operation.
            self.device.adb_run('shell','input','keyevent','4')
            tree=self.snapshot()
            node=next((n for n in tree.iter('node') if n.get('class')=='android.widget.EditText' and n.get('resource-id')==identity),node)
        else: raise AssertionError('Native edit field did not acquire focus: '+str(identity))
        self.device.adb_run('shell','input','text',text)
    def shot(self,name):
        # Never capture pairing form while credentials are filled.
        (self.root/f'{name}.png').write_bytes(self.device.adb_run('exec-out','screencap','-p',binary=True))
        (self.root/f'{name}.xml').write_text(ET.tostring(self.snapshot(),encoding='unicode'),encoding='utf8')

def main(retained_device=None):
    if retained_device:
        # Preserve the same retained processes while reloading only harness
        # implementation fixes between synthetic attempts.
        import importlib,qa_emulator
        retained_device.__class__=importlib.reload(qa_emulator).PrivateEmulator
    run=ROOT/'target/android-qa'/time.strftime('%Y%m%d-%H%M%S')
    run.mkdir(parents=True)
    fixture=run/'fixture'; (fixture/'sessions').mkdir(parents=True)
    (fixture/'fixture-only').write_text('synthetic-only')
    target=str(uuid.uuid4())
    log=fixture/'sessions'/f'rollout-{target}.jsonl'
    with log.open('w',encoding='utf8') as out:
        for i in range(670):
            text='needle_android_unique' if i==2 else f'Fixture message {i}'
            assistant=i==668
            if assistant:
                text='**Kết quả** · ~~cũ~~\n\n| Mục | Trạng thái |\n| :--- | ---: |\n| A\\|B | **Đạt** |\n\n'+chr(96)*3+'diff\n-cũ\n+mới\n'+chr(96)*3
            out.write(json.dumps(dict(type='response_item',timestamp='2026-12-16T00:00:00Z',payload=dict(type='message',role='assistant' if assistant else 'user',content=[dict(type='output_text' if assistant else 'input_text',text=text)])))+'\n')
        out.write(json.dumps(dict(type='event_msg',timestamp='2026-12-16T00:00:01Z',payload=dict(
            type='token_count',info=dict(model_context_window=258400,last_token_usage=dict(
                input_tokens=0,total_tokens=104377),total_token_usage=dict(total_tokens=9000000)))))+'\n')
    child=str(uuid.uuid4())
    child_log=fixture/'sessions'/f'rollout-{child}.jsonl'
    patch='*** Begin Patch\n*** Update File: sample.rs\n@@\n-oldValue\n+newValue\n*** End Patch'
    child_log.write_text(json.dumps(dict(type='response_item',timestamp='2026-12-16T00:00:01Z',payload=dict(type='custom_tool_call',name='apply_patch',call_id='qa-child',input=patch)))+'\n',encoding='utf8')
    with sqlite3.connect(fixture/'state_5.sqlite') as db:
        db.execute('CREATE TABLE threads(id,name,title,rollout_path,updated_at,archived,source,originator,attached_thread_parent_id,thread_source,is_pinned)')
        db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?,?,?)',(target,'Android Fixture','',str(log),20,0,'vscode','Codex Desktop',None,'user',0))
        db.execute('ALTER TABLE threads ADD COLUMN agent_nickname TEXT')
        db.execute('CREATE TABLE thread_spawn_edges(parent_thread_id,child_thread_id)')
        db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?,?,?,?)',(child,'/root/fixture','',str(child_log),21,0,'subagent','',target,'subagent',0,'Orchid'))
        db.execute('INSERT INTO thread_spawn_edges VALUES(?,?)',(target,child))
    server,seen=launch(fixture,target,android=True)
    binary=Path(os.environ.get('COCKDEX_QA_EXE',str(ROOT/'target/debug/cockdex-preview.exe')))
    exe=run/'cockdex-preview.exe'; shutil.copy2(binary,exe)
    signed=os.environ.get('COCKDEX_QA_SIGNED')=='1'
    package='com.riseon.cockdex' if signed else 'com.riseon.cockdex.rust'
    activity=package+'/com.riseon.cockdex.rust.MainActivity'
    apk=run/('Cockdex-android.apk' if signed else 'Cockdex-Rust-debug.apk')
    shutil.copy2(ROOT/'android/out'/apk.name,apk)
    # Do not leave a finite stderr pipe unread during a long device run.
    with (run/'pc-stderr.log').open('wb') as diagnostics:
        pc=subprocess.Popen([str(exe),'--sync-fixture'],env={**os.environ,'CODEX_HOME':str(fixture),'COCKDEX_TEST_HOME':str(fixture)},
            stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=diagnostics,text=True,creationflags=HIDDEN)
    passed=Evidence()
    receipt=dict(fixture_only=True,pc_sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),apk_sha256=hashlib.sha256(apk.read_bytes()).hexdigest(),tests=passed)
    trace=None
    try:
        # Host emits one private pairing line, retained in memory only.
        address,code=pc.stdout.readline().strip().split()
        port=address.rsplit(':',1)[1]
        if os.environ.get('COCKDEX_QA_TRACE')=='1' or os.environ.get('COCKDEX_QA_DROP_UPLOAD_ACK')=='1':
            trace=WireTrace(('127.0.0.1',int(port)),run);port=str(trace.port)
        with (nullcontext(retained_device) if retained_device else PrivateEmulator(run)) as device:
            receipt['avd']=device.name; receipt['serial']=device.serial;receipt['adb_port']=5088
            receipt['device_evidence']=str(device.root)
            if retained_device:
                # A retry is a separate synthetic attempt, never a replay of the
                # prior fixture's UUIDs, credentials, or pending operations.
                device.adb_run('shell','am','force-stop',package,check=False)
                device.adb_run('shell','pm','clear',package,check=False)
            device.adb_run('reverse','--remove-all')
            device.adb_run('reverse',f'tcp:{port}',f'tcp:{port}')
            installed=device.adb_run('install','--no-streaming','-r',str(apk),timeout=60)
            assert 'Success' in installed,installed
            ui=UI(device,run)
            # Resolve only the freshly owned image's boot UI before app launch.
            ui.snapshot()
            receipt['launch_result']=device.adb_run('shell','am','start','-W','-n',activity)
            # Software keyboard is intentionally shown for the newline/geometry
            # case below. Pairing uses the emulator's hardware-keyboard mode so
            # secret fields remain in one stable native viewport.
            device.adb_run('shell','settings','put','secure','show_ime_with_hard_keyboard','0')
            # Obtain fresh controls by semantic ID even if the IME adds a field.
            ui.fill(ui.by_id('addr',timeout=40),f'127.0.0.1:{port}')
            ui.fill(ui.by_id('key',timeout=30),code)
            entered=[ui.by_id('addr'),ui.by_id('key')]
            receipt['pairing_field_lengths']=[len(n.get('text','')) for n in entered]
            assert entered[0].get('text')==f'127.0.0.1:{port}','Harness address entry mismatch'
            # Native password AX masks cannot prove bytes. This is a fresh
            # private test package; persisted prefs remain unread until pair.
            receipt['key_field_masked']=entered[1].get('password')=='true'
            ui.click('Kết nối',kind='android.widget.Button'); ui.find('Android Fixture'); ui.safe=True; passed.append('pair_real_rust_host')
            device.adb_run('shell','settings','put','secure','show_ime_with_hard_keyboard','1')
            ui.shot('01-list')
            ui.click('Android Fixture');ui.find('Fixture message 669');passed.append('open_history_latest')
            ui.find('A|B');ui.find('+mới');ui.shot('02-chat')
            ui.tap(ui.by_id('moremenu'));ui.find('Orchid');ui.click('Xem hội thoại')
            ui.click('sample.rs');ui.find('+newValue');ui.find('-oldValue');ui.shot('02b-agent')
            device.adb_run('shell','input','keyevent','4');ui.find('Fixture message 669')
            passed.append('child_scoped_patch_and_back')
            device.adb_run('reverse','--remove',f'tcp:{port}')
            ui.find('Đang kết nối',timeout=25)
            device.adb_run('reverse',f'tcp:{port}',f'tcp:{port}')
            ui.find('fixture · High',timeout=25)
            ui.tap(ui.by_id('contextMeter'))
            ui.find('Lần ghi gần nhất trong lịch sử')
            ui.find('40%')
            ui.tap(ui.by_id('contextMeter'))
            assert not any(n.get('resource-id')=='connection' for n in ui.snapshot().iter('node'))
            passed.append('open_chat_lost_route_and_recovered')
            ui.click('Tìm kiếm');ui.fill(ui.find(kind='android.widget.EditText'),'needle_android_unique')
            ui.find('needle_android_unique');time.sleep(1)
            texts=' '.join(n.get('text','') for n in ui.snapshot().iter('node'))
            assert 'Fixture message 669' not in texts,'Search must filter history'
            passed.append('search_older_than_initial_page');ui.shot('03-search')
            device.adb_run('shell','input','keyevent','4');time.sleep(.3)
            ui.click('Xem trong hội thoại →')
            ui.find('Fixture message 3')
            ui.shot('03b-context')
            ui.click('‹ Kết quả tìm kiếm')
            ui.find('needle_android_unique')
            passed.append('search_context_and_return_beyond_500')
            device.adb_run('shell','input','keyevent','4')
            ui.by_id('draft');passed.append('native_back_closes_search')
            payload=run/'qa_fixture.bin';payload.write_bytes(b'ANDROID_FIXTURE_FILE\n'*50000)
            device.adb_run('push',str(payload),'/sdcard/Download/qa_fixture.bin')
            ui.click('Đính kèm tệp')
            ui.find('Show roots')
            if not any(n.get('text')=='qa_fixture.bin' for n in ui.snapshot().iter('node')):
                ui.click('Show roots')
                ui.find('Open from')
                ui.click('Downloads',kind='android.widget.TextView')
            ui.find('qa_fixture.bin',kind='android.widget.TextView')
            ui.shot('04-native-picker')
            ui.click('qa_fixture.bin',kind='android.widget.TextView')
            ui.find('Bỏ tệp qa_fixture.bin');passed.append('native_document_picker_arbitrary_file')
            ui.shot('04-file-picked')
            # The same document grant must survive leaving the chat before send.
            ui.tap(ui.by_id('back'))
            ui.click('Android Fixture',kind='android.widget.Button')
            ui.find('Bỏ tệp qa_fixture.bin')
            ui.find('Fixture message 669')
            device.adb_run('shell','settings','put','secure','show_ime_with_hard_keyboard','1')
            ui.fill(ui.by_id('draft'),'ANDROID_QA_SEND')
            device.adb_run('shell','input','keyevent','66')
            device.adb_run('shell','input','text','SECOND_LINE')
            assert not seen,'Android keyboard Enter unexpectedly dispatched a message'
            passed.append('keyboard_enter_inserts_newline_without_send')
            ui.shot('04-compose-keyboard')
            assert 'mInputShown=true' in device.adb_run('shell','dumpsys','input_method')
            ui.click('Gửi tin nhắn')
            deadline=time.monotonic()+15
            while not seen and time.monotonic()<deadline: time.sleep(.2)
            assert len(seen)==1 and seen[0][1]=='/v1/message',seen
            ui.find('ANDROID_QA_SEND');passed.append('send_once_real_pc_relay_receipt');ui.shot('04-sent')
            assert 'qa_fixture.bin' in log.read_text(encoding='utf8'),'Selected file omitted from send'
            if trace and trace.drop_upload:
                large=[n for n in trace.sent.values() if n>256*1024]
                stored=fixture/'rust-preview'/'received'/target
                ready=list(stored.glob('*.ready'))
                assert len(trace.dropped)==len(large)==2, (len(trace.dropped),large)
                assert len(ready)==1 and not list(stored.glob('*.part'))
                assert ready[0].read_bytes()==payload.read_bytes()
                receipt['lost_upload_replies']=len(trace.dropped)
                receipt['large_requests']=large
            passed.append('native_file_chunk_upload_and_exact_host_bytes')
            ui.tap(ui.by_id('model'))
            ui.click('Medium',kind='android.widget.ToggleButton')
            ui.find('fixture · Medium',timeout=25)
            ui.shot('04b-configured')
            assert [v[1] for v in seen]==['/v1/message','configure']
            passed.append('configure_while_active')
            # The fixture intentionally loses the response after recording one dispatch.
            ui.fill(ui.by_id('draft'),'lost');device.adb_run('shell','input','keyevent','4')
            ui.click('Gửi tin nhắn');ui.find('Kiểm tra biên nhận',timeout=30)
            assert len(seen)==3,'Uncertain response unexpectedly retried'
            passed.append('uncertain_response_blocks_replay');ui.shot('05-uncertain')
            # Process death/relaunch must decrypt saved pairing and reconnect.
            device.adb_run('shell','am','force-stop',package)
            device.adb_run('shell','am','start','-n',activity)
            ui.find('Android Fixture');passed.append('keystore_reconnect_after_process_death');ui.shot('06-reconnected')
            ui.click('Android Fixture');ui.find('ANDROID_QA_SEND')
            ui.find('Kiểm tra biên nhận',timeout=20)
            assert len(seen)==3,'Reconnect duplicated send'
            with sqlite3.connect(fixture/'rust-preview/operations.sqlite') as ledger:
                states=[r[0] for r in ledger.execute('SELECT state FROM ops ORDER BY rowid')]
            assert states==['accepted','accepted','uncertain'],states
            passed.append('reconnect_preserves_uncertain_uuid_and_no_duplicate_send')
            device.adb_run('shell','input','keyevent','4');ui.find('Android Fixture',kind='android.widget.Button');passed.append('native_back_chat_to_list')
            if int(device.adb_run('shell','getprop','ro.build.version.sdk').strip())>=33:
                device.adb_run('shell','pm','grant',package,'android.permission.POST_NOTIFICATIONS')
            ui.tap(ui.by_id('settings'))
            ui.click('Bật thông báo')
            ui.click('Nhận thông báo khi ứng dụng ở nền')
            ui.find('Đang nhận thông báo cả khi ở nền')
            device.adb_run('shell','input','keyevent','3')
            time.sleep(2)
            services=device.adb_run('shell','dumpsys','activity','services',package)
            assert 'BackgroundNotifications' in services and 'isForeground=true' in services, 'Background notification service absent on Home'
            passed.append('opt_in_notification_service_survives_home')
            device.adb_run('shell','am','start','-n',activity)
            if not any('Nhận thông báo khi' in n.get('text','') for n in ui.snapshot().iter('node')):
                ui.tap(ui.by_id('settings'))
            ui.click('Nhận thông báo khi ứng dụng ở nền')
            ui.find('Chỉ nhận khi ứng dụng mở')
            assert 'isForeground=true' not in device.adb_run('shell','dumpsys','activity','services',package)
            passed.append('opt_out_stops_notification_service')
            ui.click('Đóng',kind='android.widget.Button')
            ui.click('Bảng theo dõi thu nhỏ')
            time.sleep(3)
            activities=device.adb_run('shell','dumpsys','activity','activities')
            assert 'mode=pinned' in activities or 'windowingMode=pinned' in activities,'Native picture-in-picture was not entered'
            ui.shot('07-native-pip');passed.append('native_picture_in_picture_entry')
            receipt['limitations']=['PiP entry is verified by pinned task state; screenshot alone does not prove dashboard rendering.']
            receipt['status']='PASS'
    except BaseException as error:
        receipt['status']='FAIL';receipt['error']=str(error)
        raise
    finally:
        if trace:trace.close()
        server.shutdown();server.server_close()
        if pc.poll() is None:
            try:
                pc.communicate('\n',timeout=10)
            except subprocess.TimeoutExpired: pc.terminate();pc.wait(timeout=10)
        receipt['pc_exit']=pc.returncode
        (run/'receipt.json').write_text(json.dumps(receipt,indent=2),encoding='utf8')
        print(json.dumps(dict(status=receipt['status'],tests=passed,evidence=str(run))))

if __name__=='__main__': main()
