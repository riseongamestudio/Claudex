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
        if check and p.returncode:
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
            'hw.ramSize=1536','hw.cpu.ncore=2','disk.dataPartition.size=4G',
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
                    self.adb_run('shell','input','keyevent','82')
                    for key in ('window_animation_scale','transition_animation_scale','animator_duration_scale'):
                        self.adb_run('shell','settings','put','global',key,'0')
                    time.sleep(3)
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
