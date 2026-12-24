from pathlib import Path
import hashlib, json, struct, zipfile, datetime

r=Path(__file__).resolve().parent
h=lambda b:hashlib.sha256(b).hexdigest()
receipt=json.loads((r/'receipt.json').read_text())
artifact=r/'review-output'/receipt['artifact']['name']
assert h(artifact.read_bytes())==receipt['artifact']['sha256']
with zipfile.ZipFile(artifact) as z:
    binary=z.read('Claudex.app/Contents/MacOS/Claudex')
    assert h(binary)==receipt['artifact']['binary_sha256']
    assert b'Claudex notification skipped: permission is not authorized' in binary
    sounds=[]
    for original in receipt['notification_sounds']:
        data=z.read('Claudex.app/Contents/Resources/'+original['name'])
        assert h(data)==original['sha256']
        assert len(data)==original['bytes']
        assert data[:4]==b'FORM' and data[8:12]==b'AIFF'
        frames=struct.unpack('>I',data[22:26])[0]
        sounds.append(dict(original, duration_seconds=frames/44100))
    assert sounds[0]['sha256']!=sounds[1]['sha256']
for img in receipt['offscreen_images']:
    assert h((r/'review-output/offscreen'/img['name']).read_bytes())==img['sha256']
summary={'status':'PASS', 'verified_utc':datetime.datetime.now(datetime.timezone.utc).isoformat(),
         'receipt_sha256':h((r/'receipt.json').read_bytes()), 'artifact_sha256':h(artifact.read_bytes()),
         'binary_sha256':h(binary), 'images_verified':len(receipt['offscreen_images']),
         'notification_reauthorization_marker_in_binary':True, 'sounds':sounds,
         'verification_scope':'Downloaded artifact bytes and images; no installation, launch, permission prompt or playback'}
(r/'local-verification.json').write_text(json.dumps(summary,indent=2))
print(json.dumps(summary))
