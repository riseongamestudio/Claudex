#!/bin/sh
# Isolated host2-compatible build. Never install, launch or change live services.
set -eu
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
archive=$1
expected=$2
candidate=$3
case "$candidate" in *[!A-Za-z0-9_-]*|'') exit 2;; esac
[ "$(uname -s)" = Darwin ]
[ "$(shasum -a 256 "$archive" | awk '{print $1}')" = "$expected" ]
lock=/tmp/claudex-native-candidate-build.lock
mkdir "$lock" || { echo 'Another isolated build owns the shared compiler cache' >&2; exit 3; }
export CLAUDEX_CACHE_LOCK_HELD=1
stage=
cache_ready=0
cache_finished=0
prune_cache() {
  label=$1
  log="$stage/$2"
  if ! python3 "$stage/native-ui/tools/mac_cache.py" prune > "$log.json" 2> "$log.err"; then
    printf '%s\n' '{"status":"error","reason":"cache_check_failed"}' > "$log.json"
  fi
  printf 'CLAUDEX_MAC_CACHE_%s=%s\n' "$label" "$(cat "$log.json")"
  if grep -Eq '"status" *: *"(deferred|error)"' "$log.json"; then
    printf 'Claudex cache maintenance incomplete at %s. See %s.json and .err\n' "$label" "$log" >&2
  fi
}
finish() {
  code=$?
  trap - EXIT
  set +e
  if [ "$cache_ready" = 1 ] && [ "$cache_finished" = 0 ]; then
    prune_cache FINAL cache-prune
  fi
  rmdir "$lock"
  [ -n "$stage" ] || exit "$code"
  printf '%s\n' "$code" > "$stage/build-exit-code.txt"
  if [ ! -f "$stage/receipt.json" ]; then
    python3 - "$stage" "$code" <<'PY'
import datetime,json,pathlib,sys
p=pathlib.Path(sys.argv[1])
(p/'receipt.json').write_text(json.dumps({'status':'FAIL','exit_code':int(sys.argv[2]),'created_utc':datetime.datetime.now(datetime.timezone.utc).isoformat(),'scope':'isolated candidate package','stage':str(p),'logs':[x.name for x in p.glob('*.log')],'live_apps_touched':False},indent=2))
PY
  fi
  printf 'CLAUDEX_MAC_STAGE=%s\nCLAUDEX_MAC_EXIT=%s\n' "$stage" "$code"
  exit "$code"
}
trap finish EXIT
stage=$(mktemp -d "/tmp/claudex-native-$candidate.XXXXXXXX")
printf '%s\n' "$stage" > "/tmp/claudex-native-$candidate-stage.txt"
tar -xzf "$archive" -C "$stage"
cd "$stage"
python3 - <<'PY'
from pathlib import Path
import hashlib,json,re,subprocess
r=Path.cwd(); m=json.loads((r/'source-manifest.json').read_text())
for item in m['files']:
 p=r/item['path']; assert p.is_file() and hashlib.sha256(p.read_bytes()).hexdigest()==item['sha256'],item['path']
pin='a34b63dc7b648e077661e8fe58cb21ff27ac2908'
manifest=r/'native-ui/Cargo.toml'; lockfile=r/'native-ui/Cargo.lock'
# Local preparation parses Cargo TOML/lock with Python3.11 and puts the reviewed
# mode into this hash-bound manifest. The Mac system Python is3.9: do not add a
# parser dependency or rewrite TOML in vendored mode. Cargo metadata independently
# proves the selected package after compilation.
assert pin==m['peerlink_rev']
source=m.get('peerlink_source',{'mode':'pinned_git_cache','path':'/tmp/claudex-peerlink-a34b63d'})
if source['mode']=='vendored_patch':
 assert source['path']=='native-ui/vendor/peerlink' and source['base_rev']==pin
 vendor=r/source['path']
 actual=sorted(p.relative_to(r).as_posix() for p in vendor.rglob('*') if p.is_file())
 files=source['files'];assert actual==sorted(f['path'] for f in files)
 assert source['tree_sha256']==hashlib.sha256(json.dumps(files,sort_keys=True,separators=(',',':')).encode()).hexdigest()
 for f in files:
  p=r/f['path'];assert p.stat().st_size==f['bytes'] and hashlib.sha256(p.read_bytes()).hexdigest()==f['sha256'],f['path']
 assert all((vendor/p).is_file() for p in ('LICENSE','Cargo.toml','src/lib.rs','src/stream.rs'))
 peerlink_path=source['path'];cargo_rewritten=False
else:
 assert source['mode']=='pinned_git_cache'
 cache='/tmp/claudex-peerlink-a34b63d'
 assert subprocess.check_output(['git','-C',cache,'rev-parse','HEAD'],text=True).strip()==pin
 status=subprocess.check_output(['git','-C',cache,'status','--porcelain'],text=True).strip()
 assert status in ('','?? .cargo-ok')
 s=manifest.read_text()
 s,n=re.subn(r'peerlink\s*=\s*\{\s*git\s*=\s*"[^"]+"\s*,\s*rev\s*=\s*"a34b63dc7b648e077661e8fe58cb21ff27ac2908"\s*\}', 'peerlink={path="/tmp/claudex-peerlink-a34b63d"}',s);assert n==1;manifest.write_text(s)
 s=lockfile.read_text()
 s,n=re.subn(r'(name = "peerlink"\nversion = "0.1.0"\n)source = "[^"\n]+a34b63dc7b648e077661e8fe58cb21ff27ac2908[^"\n]*"\n',r'\1',s);assert n==1;lockfile.write_text(s)
 peerlink_path=cache;cargo_rewritten=True
p=r/'package-native-macos.sh';s=p.read_text()
old='stage="$(mktemp -d "$target_dir/claudex-native.XXXXXXXX")"'
assert s.count(old)==1
s=s.replace(old,'cache_dir="$target_dir"\ntarget_dir="$PWD/review-output"\nmkdir -p "$target_dir"\n'+old)
old='cp "$target_dir/$target/release/claudex-native-ui"';assert s.count(old)==1
s=s.replace(old,'cp "$cache_dir/$target/release/claudex-native-ui"');p.write_text(s)
# Snapshot tar entries intentionally have deterministic epoch timestamps. Cargo
# can otherwise reuse stale local-path dependencies in the shared compiler cache
# even though their verified bytes changed. Refresh only staged input mtimes;
# keep every source byte and the immutable archive unchanged.
for item in m['files']:
 (r/item['path']).touch()
(r/'staging-substitutions.json').write_text(json.dumps({'manifest_inputs_verified':len(m['files']),'staged_input_mtimes_refreshed':len(m['files']),'peerlink_rev':m['peerlink_rev'],'peerlink_mode':source['mode'],'peerlink_path':peerlink_path,'cargo_manifest_lock_rewritten':cargo_rewritten,'vendor_tree_sha256':source.get('tree_sha256'),'production_source_changed':False,'package_output':'review-output'},indent=2))
PY
export CARGO_TARGET_DIR=/tmp/claudex-native-latest-312/native-ui/target
# Every candidate has a new source path: incremental data is never reused and grew to 23 GB.
export CARGO_INCREMENTAL=0
export CARGO_NET_OFFLINE=true
cache_ready=1
prune_cache BEFORE cache-prune-before
python3 - <<'PY'
import shutil
free = shutil.disk_usage('/private/tmp').free
if free < 20 * 2**30:
    raise SystemExit('Claudex build needs 20 GiB free; only %.2f GiB remain. No compiler started.' % (free / 2**30))
PY
sh ./package-native-macos.sh > package.log 2>&1
cargo run --manifest-path native-ui/Cargo.toml --locked --example offscreen_review -- "$stage/review-output/offscreen" > offscreen.log 2>&1
CLAUDEX_SCROLL_REVIEW=1 cargo run --manifest-path native-ui/Cargo.toml --locked --example offscreen_review -- "$stage/review-output/scroll-review" > scroll-review.log 2>&1
CLAUDEX_FIND_REVIEW=1 cargo run --manifest-path native-ui/Cargo.toml --locked --example offscreen_review -- "$stage/review-output/find-review" > find-review.log 2>&1
# Verify the local SDK's exact Cargo resolution and frozen bytes after build.
python3 - <<'PY'
from pathlib import Path
import hashlib,json,subprocess
r=Path.cwd();m=json.loads((r/'source-manifest.json').read_text())
source=m.get('peerlink_source',{'mode':'pinned_git_cache','path':'/tmp/claudex-peerlink-a34b63d'})
metadata=json.loads(subprocess.check_output(['cargo','metadata','--offline','--locked','--no-deps','--manifest-path','native-ui/Cargo.toml','--format-version','1'],text=True))
root=next(p for p in metadata['packages'] if p['name']=='claudex-native-ui')
dependency=next(p for p in root['dependencies'] if p['name']=='peerlink')
if source['mode']=='vendored_patch':
 host=next(line.split(': ',1)[1] for line in subprocess.check_output(['rustc','-vV'],text=True).splitlines() if line.startswith('host: '))
 metadata=json.loads(subprocess.check_output(['cargo','metadata','--offline','--locked','--filter-platform',host,'--manifest-path','native-ui/Cargo.toml','--format-version','1'],text=True))
 package=next(p for p in metadata['packages'] if p['name']=='peerlink')
 assert package['source'] is None and Path(package['manifest_path']).resolve()==(r/source['path']/'Cargo.toml').resolve()
 assert package['version']==source['package_version']
 names=[f['path'] for f in source['files']]+['native-ui/Cargo.toml','native-ui/Cargo.lock']
 for name in names:
  expected=next(f for f in m['files'] if f['path']==name)
  assert hashlib.sha256((r/name).read_bytes()).hexdigest()==expected['sha256'],name
else:
 assert Path(dependency['path']).resolve()==Path(source['path']).resolve()
(r/'peerlink-resolution.json').write_text(json.dumps({'status':'PASS','mode':source['mode'],'base_rev':m['peerlink_rev'],'resolved_path':source['path'],'vendor_tree_sha256':source.get('tree_sha256'),'vendor_manifest_lock_unchanged':source['mode']=='vendored_patch'},indent=2))
PY
app=$(find review-output -name Claudex.app -type d | head -1)
codesign --verify --strict --verbose=2 "$app" > codesign-verify.log 2>&1
otool -L "$app/Contents/MacOS/Claudex" > linked-libraries.log
file "$app/Contents/MacOS/Claudex" > binary-format.log
sw_vers > host.log
hostname >> host.log
python3 - <<'PY'
from pathlib import Path
import datetime,hashlib,json,re
r=Path.cwd();h=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
m=json.loads((r/'source-manifest.json').read_text());app=next((r/'review-output').glob('claudex-native.*/Claudex.app'))
art=next((r/'review-output').glob('Claudex-native-macos-*.zip'))
summary=re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored',(r/'package.log').read_text());assert summary
webkit=bool(re.search(r'WebKit|WebView',(r/'linked-libraries.log').read_text()));assert not webkit
images=sorted((r/'review-output').glob('*review/*.png'))+sorted((r/'review-output/offscreen').glob('*.png'))
receipt={'status':'PASS','candidate':m['candidate'],'created_utc':datetime.datetime.now(datetime.timezone.utc).isoformat(),'scope':'isolated macOS packaging and offscreen rendering only','native_renderer':'Rust/Slint software renderer; winit; no linked WebKit','source_manifest_sha256':h(r/'source-manifest.json'),'files_verified':len(m['files']),'checks':{'cargo_fmt':'PASS','cargo_test':{'passed':sum(int(x[0]) for x in summary),'failed':sum(int(x[1]) for x in summary),'ignored':sum(int(x[2]) for x in summary)},'release_build':'PASS','strict_codesign':'PASS','offscreen_pngs':len(images),'webkit_linked':webkit},'artifact':{'path':str(art),'bytes':art.stat().st_size,'sha256':h(art),'binary_sha256':h(app/'Contents/MacOS/Claudex')},'limitations':['Ad-hoc signing only; not notarized','No installation, app launch, live blur pixel check, IME, accessibility, tray or notification runtime validation']}
receipt['peerlink_resolution']=json.loads((r/'peerlink-resolution.json').read_text())
(r/'receipt.json').write_text(json.dumps(receipt,indent=2));print(json.dumps(receipt))
PY
prune_cache FINAL cache-prune
cache_finished=1
tar -czf "/tmp/claudex-native-$candidate-result.tgz" receipt.json source-manifest.json staging-substitutions.json peerlink-resolution.json cache-prune-before.json cache-prune-before.err cache-prune.json cache-prune.err package.log offscreen.log scroll-review.log find-review.log codesign-verify.log linked-libraries.log binary-format.log host.log review-output
printf 'CLAUDEX_MAC_RESULT=/tmp/claudex-native-%s-result.tgz\n' "$candidate"
