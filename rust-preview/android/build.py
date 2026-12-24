"""Package the JNI core with installed Windows Android SDK tools (see BUILD.md)."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent
ZXING_SHA256 = '71de5d89341b5fcf5dd89da7f44e84d825d0e084cdf3ec77c9abe26b0f0ceb13'
ZXING_URL = 'https://repo.maven.apache.org/maven2/com/google/zxing/core/3.5.4/core-3.5.4.jar'


def ensure_zxing(path):
    """Use verified local bytes; fetch only a missing artifact, never repair corruption."""
    if path.exists():
        if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != ZXING_SHA256:
            raise RuntimeError('Pinned ZXing dependency changed; inspect/remove it explicitly before fetching again')
        return path
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = None
    try:
        # Bound both the network wait and response size; publish only verified bytes.
        with urllib.request.urlopen(ZXING_URL, timeout=30) as response:
            payload = response.read(2 * 1024 * 1024 + 1)
        if hashlib.sha256(payload).hexdigest() != ZXING_SHA256:
            raise RuntimeError('Downloaded ZXing SHA-256 does not match the pinned artifact')
        with tempfile.NamedTemporaryFile(dir=path.parent, prefix='.zxing-', suffix='.tmp', delete=False) as stream:
            temporary = Path(stream.name)
            stream.write(payload)
        os.replace(temporary, path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
    return path


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--release', action='store_true', help='Use explicit production signing and version inputs')
    parser.add_argument('--version-code', type=int)
    parser.add_argument('--version-name')
    parser.add_argument('--keystore', type=Path)
    parser.add_argument('--key-alias')
    args = parser.parse_args(argv)
    if args.version_code is not None and not 1 <= args.version_code <= 2100000000:
        parser.error('--version-code must be between 1 and 2100000000')
    if args.version_name is not None and not args.version_name.strip():
        parser.error('--version-name must not be empty')
    if args.release:
        if args.version_code is None or args.version_name is None or args.keystore is None or not args.key_alias:
            parser.error('--release requires --version-code, --version-name, --keystore and --key-alias')
        if not args.keystore.is_file():
            parser.error('release keystore does not exist')
        if args.keystore.resolve() == (Path.home() / '.android/debug.keystore').resolve() or args.key_alias.lower() == 'androiddebugkey':
            parser.error('release mode refuses the default Android debug key')
        if not os.environ.get('CLAUDEX_ANDROID_KS_PASS') or not os.environ.get('CLAUDEX_ANDROID_KEY_PASS'):
            parser.error('release mode requires CLAUDEX_ANDROID_KS_PASS and CLAUDEX_ANDROID_KEY_PASS in the environment')
    elif args.keystore is not None or args.key_alias is not None:
        parser.error('custom signing requires --release')
    return args


def run(*args):
    subprocess.run(list(map(str, args)), check=True, cwd=ROOT,
                   creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))


def package_manifest(src, out, release):
    if not release:
        return src
    # JNI names remain in the Java namespace. Only the published app ID
    # and its two provider authorities change, so preview and release coexist.
    import xml.etree.ElementTree as ET
    ns = 'http://schemas.android.com/apk/res/android'
    ET.register_namespace('android', ns)
    tree = ET.parse(src)
    root = tree.getroot()
    java = root.attrib['package']
    package = 'com.riseon.cockdex'
    root.set('package', package)
    for item in root.findall('./application/*'):
        name = item.get('{%s}name' % ns, '')
        if name.startswith('.'):
            item.set('{%s}name' % ns, java + name)
        if item.tag == 'provider':
            key = '{%s}authorities' % ns
            item.set(key, package + item.attrib[key][len(java):])
    path = out / 'AndroidManifest.xml'
    tree.write(path, encoding='utf-8', xml_declaration=True)
    return path


def main(argv=None):
    args = parse_args(argv)
    version = tomllib.loads((ROOT.parent / 'Cargo.toml').read_text('utf-8'))['package']['version']
    if args.release and args.version_name != version:
        raise ValueError('Android release version must match Claudex desktop')
    out = ROOT / 'out'
    sdk = Path(os.environ.get('ANDROID_HOME') or Path(os.environ['LOCALAPPDATA']) / 'Android/Sdk')
    jdk = Path(os.environ.get('JAVA_HOME') or Path(os.environ['ProgramFiles']) / 'Android/Android Studio/jbr') / 'bin'
    bt = sdk / 'build-tools/36.1.0'
    api = sdk / 'platforms/android-36/android.jar'
    src = ROOT / 'app/src/main'
    zxing = ensure_zxing(ROOT / 'deps/zxing-core-3.5.4.jar')
    out.mkdir(exist_ok=True)
    classes = out / 'classes'
    classes.mkdir(exist_ok=True)
    # Generate the resource R.java symbols before compiling Java sources.  The
    # Android stats widget is a real app-widget and therefore references its
    # layout and ids from Java.  The old build order only linked resources
    # after javac, which made any new resource-backed component uncompilable.
    generated = out / 'generated'
    if generated.exists():
        for previous in generated.rglob('*.java'):
            previous.unlink()
    generated.mkdir(exist_ok=True)
    compiled_resources = out / 'compiled-res.zip'
    run(bt / 'aapt2.exe', 'compile', '--dir', src / 'res', '-o', compiled_resources)
    resource_manifest = package_manifest(src / 'AndroidManifest.xml', out, args.release)
    run(bt / 'aapt2.exe', 'link', '-I', api, '--manifest', resource_manifest, '--java', generated, '--custom-package', 'com.riseon.cockdex.rust', '-A', src / 'assets',
        '--version-code', str(args.version_code or 1), '--version-name', args.version_name or version+'-preview',
        compiled_resources, '-o', out / 'unsigned.apk')
    # Do not package stale class files from removed/renamed Java source files.
    for previous in classes.rglob('*.class'):
        previous.unlink()
    run(jdk / 'javac.exe', '-encoding', 'UTF-8', '-source', '8', '-target', '8', '-classpath',
        os.pathsep.join(map(str, [api, zxing])), '-d', classes,
        *list((src / 'java').rglob('*.java')), *list(generated.rglob('*.java')))
    run(jdk / 'java.exe', '-Xmx512m', '-cp', bt / 'lib/d8.jar', 'com.android.tools.r8.D8',
        '--lib', api, '--min-api', '26', '--output', out, zxing, *classes.rglob('*.class'))
    with zipfile.ZipFile(out / 'unsigned.apk', 'a', compression=zipfile.ZIP_DEFLATED) as archive:
        archive.write(out / 'classes.dex', 'classes.dex')
        for abi in ['arm64-v8a', 'x86_64']:
            rel = abi + '/libclaudex_phone.so'
            archive.write(ROOT / 'libs' / rel, 'lib/' + rel)
    run(bt / 'zipalign.exe', '-f', '-P', '16', '4', out / 'unsigned.apk', out / 'aligned.apk')
    apk = out / ('Claudex-android.apk' if args.release else 'Claudex-Rust-debug.apk')
    sign = [jdk / 'java.exe', '-jar', bt / 'lib/apksigner.jar']
    signing = ['--ks', args.keystore, '--ks-key-alias', args.key_alias,
               '--ks-pass', 'env:CLAUDEX_ANDROID_KS_PASS', '--key-pass', 'env:CLAUDEX_ANDROID_KEY_PASS'] if args.release else [
                   '--ks', Path.home() / '.android/debug.keystore', '--ks-key-alias', 'androiddebugkey', '--ks-pass', 'pass:android']
    run(*sign, 'sign', *signing, '--out', apk, out / 'aligned.apk')
    run(*sign, 'verify', '--verbose', apk)
    print('APK', apk, apk.stat().st_size, hashlib.sha256(apk.read_bytes()).hexdigest())


if __name__ == '__main__':
    main()
