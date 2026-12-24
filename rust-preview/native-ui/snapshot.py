from pathlib import Path
import datetime, hashlib, json, subprocess, tarfile

root = Path(__file__).resolve().parents[4]
out = Path(__file__).resolve().parent
previous = json.loads((root / 'native-ui/target/review316/mac/source-manifest.json').read_text())
paths = sorted(v['path'] for v in previous['files'])
files = []
for name in paths:
    data = (root / name).read_bytes()
    files.append({'path': name, 'bytes': len(data), 'sha256': hashlib.sha256(data).hexdigest()})
manifest = {'candidate': '317', 'created_utc': datetime.datetime.now(datetime.timezone.utc).isoformat(),
            'git_head': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=root, text=True).strip(),
            'dirty_source': True, 'files': files}
(out / 'source-manifest.json').write_text(json.dumps(manifest, indent=2))
with tarfile.open(out / 'source.tgz', 'w:gz') as archive:
    for name in paths:
        archive.add(root / name, arcname=name)
    archive.add(out / 'source-manifest.json', arcname='source-manifest.json')
for item in files:
    assert hashlib.sha256((root / item['path']).read_bytes()).hexdigest() == item['sha256'], 'source changed during snapshot: ' + item['path']
print(json.dumps({'files': len(files), 'archive_sha256': hashlib.sha256((out / 'source.tgz').read_bytes()).hexdigest(),
                  'manifest_sha256': hashlib.sha256((out / 'source-manifest.json').read_bytes()).hexdigest(),
                  'ui_sha256': next(f['sha256'] for f in files if f['path']=='native-ui/ui/app.slint'),
                  'mac_notifications_m_sha256': next(f['sha256'] for f in files if f['path']=='native-ui/src/mac_notifications.m')}))
