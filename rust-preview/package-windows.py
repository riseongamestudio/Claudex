"""Build and verify a portable Windows ZIP without launching a visible app."""
from pathlib import Path
import hashlib, os, subprocess, sys, tempfile, zipfile

root = Path(__file__).resolve().parent
target = (root / os.environ.get('CARGO_TARGET_DIR', 'target')).resolve()
exe = target / 'release/cockdex-preview.exe'
dist = target / 'packages'
dist.mkdir(parents=True, exist_ok=True)
opts = dict(cwd=root, check=True, creationflags=subprocess.CREATE_NO_WINDOW)
subprocess.run(['cargo','build','--release','--locked','--jobs','2'], **opts)
subprocess.run([sys.executable,'-B','smoke.py'],env={**os.environ,'COCKDEX_SMOKE_BINARY':str(exe)},**opts)
subprocess.run(['cargo','build','--manifest-path','relay-host/Cargo.toml','--release','--locked','--target-dir',str(target),'--jobs','2'], **opts)
relay=target/'release/cockdex-desktop-relay.exe'
files = {'desktop-relay/CodexDesktopRelay.exe':relay,'Cockdex.exe':exe,'LICENSE':root.parent/'LICENSE','README.md':root/'README.md'}
name = 'Cockdex-windows-x64.zip'
with tempfile.TemporaryDirectory(dir=dist) as stage:
    package = Path(stage) / name
    with zipfile.ZipFile(package,'w',zipfile.ZIP_DEFLATED) as z:
        for item,source in files.items():
            z.write(source,item)
    with zipfile.ZipFile(package) as z:
        if z.testzip() or set(z.namelist())!=set(files) or any(z.read(k)!=p.read_bytes() for k,p in files.items()):
            raise RuntimeError('Package verification failed')
    sha = hashlib.sha256(package.read_bytes()).hexdigest()
    package.replace(dist/name)
    (dist/(name+'.sha256')).write_text(sha+'  '+name+'\n',encoding='ascii')
    print(dist/name, sha)
