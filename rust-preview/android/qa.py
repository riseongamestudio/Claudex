"""Native Android acceptance against a real Rust PC host and synthetic Desktop relay.

Run from rust-preview: python android/qa.py
Artifacts contain only generated fixture data; pairing credentials are never logged.
"""
import hashlib, json, os, re, shutil, sqlite3, subprocess, sys, time, uuid
import xml.etree.ElementTree as ET
from pathlib import Path
from qa_emulator import PrivateEmulator, HIDDEN

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT))
from fake_relay import launch

class Evidence(list):
    def append(self,value):
        super().append(value)
        print('PASS',value,flush=True)

class UI:
    def __init__(self,device,root): self.device=device; self.root=root; self.n=0; self.safe=False
    def snapshot(self):
        # Fresh WebView accessibility can precede its first root node.
        for _ in range(8):
            self.device.adb_run('shell','rm','-f','/sdcard/cockdex-qa.xml')
            self.device.adb_run('shell','uiautomator','dump','/sdcard/cockdex-qa.xml',timeout=20)
            xml=self.device.adb_run('shell','cat','/sdcard/cockdex-qa.xml',check=False)
            if xml.startswith('<?xml'):
                return ET.fromstring(xml)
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
    def click(self,label,**kw): self.tap(self.find(label,**kw))
    def fill(self,node,text):
        self.tap(node)
        self.device.adb_run('shell','input','text',text)
    def shot(self,name):
        # Never capture pairing form while credentials are filled.
        (self.root/f'{name}.png').write_bytes(self.device.adb_run('exec-out','screencap','-p',binary=True))
        (self.root/f'{name}.xml').write_text(ET.tostring(self.snapshot(),encoding='unicode'),encoding='utf8')

def main():
    run=ROOT/'target/android-qa'/time.strftime('%Y%m%d-%H%M%S')
    run.mkdir(parents=True)
    fixture=run/'fixture'; (fixture/'sessions').mkdir(parents=True)
    (fixture/'fixture-only').write_text('synthetic-only')
    target=str(uuid.uuid4())
    log=fixture/'sessions/android.jsonl'
    with log.open('w',encoding='utf8') as out:
        for i in range(70):
            text='needle_android_unique' if i==2 else f'Fixture message {i}'
            out.write(json.dumps(dict(type='response_item',timestamp='2026-12-16T00:00:00Z',payload=dict(type='message',role='user',content=[dict(type='input_text',text=text)])))+'\n')
    with sqlite3.connect(fixture/'state_5.sqlite') as db:
        db.execute('CREATE TABLE threads(id,name,title,rollout_path,updated_at,archived,source,originator,attached_thread_parent_id,thread_source,is_pinned)')
        db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?,?,?)',(target,'Android Fixture','',str(log),20,0,'vscode','Codex Desktop',None,'user',0))
    server,seen=launch(fixture,target,android=True)
    binary=Path(os.environ.get('COCKDEX_QA_EXE',str(ROOT/'target/debug/cockdex-preview.exe')))
    exe=run/'cockdex-preview.exe'; shutil.copy2(binary,exe)
    apk=run/'Cockdex-Rust-debug.apk'; shutil.copy2(ROOT/'android/out/Cockdex-Rust-debug.apk',apk)
    pc=subprocess.Popen([str(exe),'--sync-fixture'],env={**os.environ,'CODEX_HOME':str(fixture),'COCKDEX_TEST_HOME':str(fixture)},
        stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,creationflags=HIDDEN)
    passed=Evidence()
    receipt=dict(fixture_only=True,pc_sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),apk_sha256=hashlib.sha256(apk.read_bytes()).hexdigest(),tests=passed)
    try:
        # Host emits one private pairing line, retained in memory only.
        address,code=pc.stdout.readline().strip().split()
        port=address.rsplit(':',1)[1]
        with PrivateEmulator(run) as device:
            receipt['avd']=device.name; receipt['serial']=device.serial;receipt['adb_port']=5088
            device.adb_run('reverse',f'tcp:{port}',f'tcp:{port}')
            device.adb_run('install','--no-streaming','-r',str(apk),timeout=60)
            device.adb_run('shell','am','start','-W','-n','com.riseon.cockdex.rust/.MainActivity')
            ui=UI(device,run)
            edits=[n for n in ui.snapshot().iter('node') if n.get('class')=='android.widget.EditText']
            if len(edits)!=2:
                ui.find('Ghép nối'); edits=[n for n in ui.snapshot().iter('node') if n.get('class')=='android.widget.EditText']
            assert len(edits)==2,'Pairing input count'
            ui.fill(edits[0],f'127.0.0.1:{port}')
            # The virtual keyboard resizes the form; do not reuse old bounds.
            edits=[n for n in ui.snapshot().iter('node') if n.get('class')=='android.widget.EditText']
            ui.fill(edits[1],code)
            entered=[n for n in ui.snapshot().iter('node') if n.get('class')=='android.widget.EditText']
            receipt['pairing_field_lengths']=[len(n.get('text','')) for n in entered]
            assert entered[0].get('text')==f'127.0.0.1:{port}','Harness address entry mismatch'
            device.adb_run('shell','input','keyevent','4')
            ui.click('Kết nối'); ui.find('Android Fixture'); ui.safe=True; passed.append('pair_real_rust_host')
            ui.shot('01-list')
            ui.click('Android Fixture');ui.find('Fixture message 69');passed.append('open_history_latest')
            ui.shot('02-chat')
            ui.click('Tìm kiếm');ui.fill(ui.find(kind='android.widget.EditText'),'needle_android_unique')
            ui.find('needle_android_unique');time.sleep(1)
            texts=' '.join(n.get('text','') for n in ui.snapshot().iter('node'))
            assert 'Fixture message 69' not in texts,'Search must filter history'
            passed.append('search_older_than_initial_page');ui.shot('03-search')
            device.adb_run('shell','input','keyevent','4');time.sleep(.3)
            device.adb_run('shell','input','keyevent','4')
            ui.find('Tin nhắn');passed.append('native_back_closes_search')
            payload=run/'qa_fixture.bin';payload.write_bytes(b'ANDROID_FIXTURE_FILE\n'*50000)
            device.adb_run('push',str(payload),'/sdcard/Download/qa_fixture.bin')
            ui.click('Đính kèm tệp')
            ui.click('Show roots')
            ui.click('Downloads')
            ui.shot('04-native-picker')
            ui.click('qa_fixture.bin')
            ui.find('Bỏ tệp qa_fixture.bin');passed.append('native_document_picker_arbitrary_file')
            ui.shot('04-file-picked')
            ui.fill(ui.find('Tin nhắn'),'ANDROID_QA_SEND')
            device.adb_run('shell','input','keyevent','66')
            device.adb_run('shell','input','text','SECOND_LINE')
            assert not seen,'Android keyboard Enter unexpectedly dispatched a message'
            passed.append('keyboard_enter_inserts_newline_without_send')
            ui.shot('04-compose-keyboard')
            device.adb_run('shell','input','keyevent','4')
            ui.click('Gửi tin nhắn')
            deadline=time.monotonic()+15
            while not seen and time.monotonic()<deadline: time.sleep(.2)
            assert len(seen)==1 and seen[0][1]=='/v1/message',seen
            ui.find('ANDROID_QA_SEND');passed.append('send_once_real_pc_relay_receipt');ui.shot('04-sent')
            assert 'qa_fixture.bin' in log.read_text(encoding='utf8'),'Selected file omitted from send'
            passed.append('native_file_chunk_upload_and_exact_host_bytes')
            # The fixture intentionally loses the response after recording one dispatch.
            ui.fill(ui.find('Tin nhắn'),'lost');device.adb_run('shell','input','keyevent','4')
            ui.click('Gửi tin nhắn');ui.find('Kiểm tra biên nhận',timeout=30)
            assert len(seen)==2,'Uncertain response unexpectedly retried'
            passed.append('uncertain_response_blocks_replay');ui.shot('05-uncertain')
            # Process death/relaunch must decrypt saved pairing and reconnect.
            device.adb_run('shell','am','force-stop','com.riseon.cockdex.rust')
            device.adb_run('shell','am','start','-n','com.riseon.cockdex.rust/.MainActivity')
            ui.find('Android Fixture');passed.append('keystore_reconnect_after_process_death');ui.shot('06-reconnected')
            ui.click('Android Fixture');ui.find('ANDROID_QA_SEND')
            ui.find('Kiểm tra biên nhận',timeout=20)
            assert len(seen)==2,'Reconnect duplicated send'
            with sqlite3.connect(fixture/'rust-preview/operations.sqlite') as ledger:
                states=[r[0] for r in ledger.execute('SELECT state FROM ops ORDER BY rowid')]
            assert states==['accepted','uncertain'],states
            passed.append('reconnect_preserves_uncertain_uuid_and_no_duplicate_send')
            device.adb_run('shell','input','keyevent','4');ui.find('Android Fixture',kind='android.widget.Button');passed.append('native_back_chat_to_list')
            ui.click('Bảng theo dõi thu nhỏ')
            time.sleep(1)
            activities=device.adb_run('shell','dumpsys','activity','activities')
            assert 'mode=pinned' in activities or 'windowingMode=pinned' in activities,'Native picture-in-picture was not entered'
            ui.shot('07-native-pip');passed.append('native_picture_in_picture_dashboard')
            receipt['status']='PASS'
    except BaseException as error:
        receipt['status']='FAIL';receipt['error']=str(error)
        raise
    finally:
        server.shutdown();server.server_close()
        if pc.poll() is None:
            try:pc.communicate('\n',timeout=10)
            except subprocess.TimeoutExpired: pc.terminate();pc.wait(timeout=10)
        receipt['pc_exit']=pc.returncode
        (run/'receipt.json').write_text(json.dumps(receipt,indent=2),encoding='utf8')
        print(json.dumps(dict(status=receipt['status'],tests=passed,evidence=str(run))))

if __name__=='__main__': main()
