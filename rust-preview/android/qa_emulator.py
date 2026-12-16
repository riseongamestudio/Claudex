"""Disposable, hidden emulator; never uses the user's Android home or ADB 5037."""
import os, shutil, socket, subprocess, time, uuid
from pathlib import Path

HIDDEN = subprocess.CREATE_NO_WINDOW

class PrivateEmulator:
    def __init__(self, root):
        self.root = Path(root).resolve()
        allowed = Path(__file__).resolve().parents[1]/'target/android-qa'
        if not self.root.is_relative_to(allowed.resolve()):
            raise ValueError('Private QA state must remain under target/android-qa')
        self.sdk = Path(os.environ.get('ANDROID_HOME') or Path(os.environ['LOCALAPPDATA'])/'Android/Sdk')
        self.adb = self.sdk/'platform-tools/adb.exe'
        self.name = 'cockdex_rust_qa_' + uuid.uuid4().hex[:12]
        self.serial = 'emulator-5588'
        self.server = self.emulator = None
        self.logs = []
        self.env = {**os.environ, 'ANDROID_AVD_HOME':str(self.root/'avd'),
                    'ANDROID_USER_HOME':str(self.root/'user'),
                    'ANDROID_ADB_SERVER_PORT':'5088', 'ADB_SERVER_SOCKET':'tcp:127.0.0.1:5088'}

    def adb_run(self, *args, timeout=30, binary=False, check=True):
        p = subprocess.run([str(self.adb),'-P','5088','-s',self.serial,*map(str,args)],
                           env=self.env,creationflags=HIDDEN,capture_output=True,timeout=timeout)
        # Some fresh API34 app_process input commands finish with an empty
        # nonzero exit. Treat it as ambiguous and let the following native UI
        # assertions prove whether the event happened; never retry a send here.
        empty_input = args[:2]==('shell','input') and not (p.stdout+p.stderr).strip()
        if p.returncode and empty_input:
            with (self.root/'input-exit-warnings.log').open('a',encoding='utf8') as warning:
                warning.write('input command returned an empty nonzero exit; UI verification required\n')
        if check and p.returncode and not empty_input:
            raise RuntimeError('Private ADB failed: '+(p.stdout+p.stderr).decode(errors='replace')[-1000:])
        return p.stdout if binary else p.stdout.decode(errors='replace').strip()

    def __enter__(self):
        for port in (5088,5588,5589):
            with socket.socket() as s:
                s.settimeout(.3)
                if s.connect_ex(('127.0.0.1',port))==0:
                    raise RuntimeError(f'Private QA port {port} already occupied; no existing process touched')
        image = self.sdk/'system-images/android-34/google_apis_playstore/x86_64'
        if not (image/'system.img').is_file(): raise RuntimeError('Installed API34 PlayStore x86_64 image required')
        avd = self.root/'avd'/f'{self.name}.avd'
        avd.mkdir(parents=True)
        (self.root/'user').mkdir()
        (self.root/'avd'/f'{self.name}.ini').write_text(f'avd.ini.encoding=UTF-8\npath={avd}\ntarget=android-34\n')
        (avd/'config.ini').write_text('\n'.join([
            'avd.ini.encoding=UTF-8',f'avd.name={self.name}',f'avd.id={self.name}',
            'abi.type=x86_64','hw.cpu.arch=x86_64','tag.id=google_apis_playstore',
            'target=android-34',f'image.sysdir.1={image}{os.sep}',
            'hw.lcd.width=720','hw.lcd.height=1280','hw.lcd.density=320',
            'hw.ramSize=3072','hw.cpu.ncore=4','disk.dataPartition.size=4G',
            'hw.keyboard=yes','hw.gpu.enabled=yes','hw.gpu.mode=swiftshader_indirect',
            'hw.audioInput=no','hw.audioOutput=no','hw.camera.back=none','hw.camera.front=none',
            'hw.mainKeys=no','fastboot.forceColdBoot=yes','PlayStore.enabled=yes'])+'\n')
        try:
            log = open(self.root/'adb-server.log','wb'); self.logs.append(log)
            self.server = subprocess.Popen([str(self.adb),'-P','5088','nodaemon','server'],env=self.env,
                                            stdout=log,stderr=subprocess.STDOUT,creationflags=HIDDEN)
            time.sleep(1)
            if self.server.poll() is not None: raise RuntimeError('Private ADB server did not start')
            log = open(self.root/'emulator.log','wb'); self.logs.append(log)
            self.emulator = subprocess.Popen([str(self.sdk/'emulator/emulator.exe'),'-avd',self.name,
                '-port','5588','-no-window','-no-audio','-no-boot-anim','-no-snapshot',
                '-gpu','swiftshader_indirect','-no-metrics'],env=self.env,
                stdout=log,stderr=subprocess.STDOUT,creationflags=HIDDEN)
            deadline=time.monotonic()+300
            while time.monotonic()<deadline:
                if self.emulator.poll() is not None: raise RuntimeError('Private emulator exited; inspect emulator.log')
                if (self.adb_run('shell','getprop','sys.boot_completed',check=False,timeout=8)=='1'
                    and 'package:' in self.adb_run('shell','cmd','package','path','android',check=False,timeout=8)):
                    actual=self.adb_run('emu','avd','name').splitlines()[0]
                    if actual!=self.name: raise RuntimeError('Private emulator identity mismatch')
                    self.adb_run('shell','input','keyevent','82',check=False)
                    for key in ('window_animation_scale','transition_animation_scale','animator_duration_scale'):
                        self.adb_run('shell','settings','put','global',key,'0',check=False)
                    time.sleep(15)
                    (self.root/'data-space.txt').write_text(self.adb_run('shell','df','-k','/data'),encoding='utf8')
                    return self
                time.sleep(2)
            raise TimeoutError('Private emulator boot deadline')
        except BaseException:
            self.__exit__(None,None,None)
            raise

    def __exit__(self,*_):
        if self.emulator and self.emulator.poll() is None:
            try:
                crash=self.adb_run('logcat','-d','-t','200','AndroidRuntime:E','*:S',timeout=5,check=False)
                (self.root/'android-runtime.log').write_text(crash,encoding='utf8')
                (self.root/'native-crash.log').write_text(self.adb_run('logcat','-b','crash','-d',timeout=5,check=False),encoding='utf8')
            except Exception: pass
            try:
                actual=self.adb_run('emu','avd','name',timeout=5).splitlines()[0]
                if actual==self.name: self.adb_run('emu','kill',timeout=8,check=False)
            except Exception: pass
            try: self.emulator.wait(timeout=15)
            except subprocess.TimeoutExpired:
                # The retained live Popen is exclusively our fresh emulator wrapper;
                # include its QEMU child if boot failed before the console worked.
                subprocess.run(['taskkill','/PID',str(self.emulator.pid),'/T','/F'],
                               creationflags=HIDDEN,capture_output=True,timeout=10,check=True)
                self.emulator.wait(timeout=10)
        if self.server and self.server.poll() is None:
            self.server.terminate(); self.server.wait(timeout=10)
        for log in self.logs: log.close()
        # Keep logs/screenshots/receipt, but do not retain disposable multi-GB disks.
        avd = self.root/'avd'/f'{self.name}.avd'
        if avd.is_dir() and not avd.is_symlink():
            config = avd/'config.ini'
            values=dict(line.split('=',1) for line in config.read_text().splitlines() if '=' in line) if config.is_file() else {}
            if {k.strip():v.strip() for k,v in values.items()}.get('avd.name')==self.name:
                if avd.resolve().is_relative_to(self.root/'avd'):
                    shutil.rmtree(avd)

if __name__=='__main__':
    # Keep retained Popen ownership while QA code is corrected. A small local
    # command file works with piped exec sessions whose stdin is already closed.
    import sys, importlib, traceback
    root=Path(__file__).resolve().parents[1]/'target/android-qa'/('retained-'+time.strftime('%Y%m%d-%H%M%S'))
    root.mkdir(parents=True)
    with PrivateEmulator(root) as device:
        print('PRIVATE_EMULATOR_READY',device.name,str(root),flush=True)
        command_file=root/'command.txt'
        command_file.write_text('run',encoding='utf8')
        while True:
            if not command_file.exists(): time.sleep(.2);continue
            command=command_file.read_text(encoding='utf8').strip();command_file.unlink()
            if command=='stop': break
            if command!='run': continue
            import qa
            try:
                importlib.reload(qa).main(device)
                break
            except Exception: traceback.print_exc()
            print('PRIVATE_EMULATOR_RETAINED_READY',flush=True)
