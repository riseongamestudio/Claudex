"""Build an isolated, native Slint/Firebase APK; never install or request a token."""
from pathlib import Path
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import time
import xml.etree.ElementTree as ET
import zipfile

ANDROID = Path(__file__).resolve().parent
REPO = ANDROID.parent.parent
PROJECT = ANDROID / 'native-gradle'
GENERATED = PROJECT / '.generated'
APP = GENERATED / 'app'
ARTIFACTS = GENERATED / 'artifacts'
NS = '{http://schemas.android.com/apk/res/android}'
NDK = '30.0.16248370'
ZXING_SHA = '71de5d89341b5fcf5dd89da7f44e84d825d0e084cdf3ec77c9abe26b0f0ceb13'
ABIS = {'arm64-v8a': 'aarch64-linux-android', 'x86_64': 'x86_64-linux-android'}
JAVA_SOURCES = [
    'ClaudexApplication.java', 'NoticeService.java', 'NativeMediaActivity.java',
    'NativeBubbleBridge.java', 'ConversationBrand.java', 'BubbleGate.java', 'QuestionActions.java',
    *['app/src/main/java/com/riseon/cockdex/rust/' + name + '.java' for name in (
        'NativeStatsWidgetV2', 'NativeDocumentPickerActivity',
        'NativeNotificationClickActivity', 'QrScannerActivity', 'NativeQrBridge',
        'NoticeSounds', 'NativeStatsWidget', 'NativeGallery', 'NativeCameraActivity',
        'AppUpdate', 'ReleaseCheck', 'UpdateIntegrity', 'UpdateApkProvider')],
]


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def copy(source, target, inputs):
    if not source.is_file():
        raise RuntimeError(f'Missing packaging input: {source}')
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, target)
    inputs.append({'path': str(source), 'sha256': sha(source), 'bytes': source.stat().st_size})


def needed(sdk, library, directory):
    """The library and what it loads from beside it. The build directory also
    keeps outputs of older names and crates' own unused libraries."""
    readelf = sdk / 'ndk' / NDK / 'toolchains/llvm/prebuilt/windows-x86_64/bin/llvm-readelf.exe'
    found, waiting = [], [library]
    while waiting:
        lib = waiting.pop()
        found.append(lib)
        listing = subprocess.run([str(readelf), '-d', str(lib)], check=True, capture_output=True, text=True).stdout
        for name in re.findall(r'\(NEEDED\).*\[(.+?)\]', listing):
            beside = directory / name
            if name != 'libc++_shared.so' and beside.is_file() and beside not in found + waiting:
                waiting.append(beside)
    return found


def verify_native_libraries(sdk, native=None):
    """Fail before packaging/installing stale or incorrectly copied Cargo output."""
    native = native or ANDROID.parent / 'native-ui'
    common = [native / name for name in ('Cargo.toml', 'Cargo.lock', 'build.rs')]
    common.extend(sorted((native / 'ui').rglob('*.slint')))
    libraries, inputs = {}, set(common)
    for abi, triple in ABIS.items():
        directory = native / 'target/android-libs' / abi
        staged = directory / 'libclaudex_native_ui.so'
        built = native / 'target' / triple / 'release/libclaudex_native_ui.so'
        depfile = built.with_suffix('.d')
        line = depfile.read_text('utf-8').splitlines()[0]
        dependencies = [Path(item.replace('\\ ', ' ')) for item in
                        re.split(r'(?<!\\) +', line.split(': ', 1)[1]) if item]
        if native / 'src/lib.rs' not in dependencies:
            raise RuntimeError(f'{abi} invalid Cargo input list: {depfile}')
        newest = max([*common, *dependencies], key=lambda path: path.stat().st_mtime_ns)
        if sha(staged) != sha(built):
            raise RuntimeError(f'{abi} staged library differs from Cargo build: {built}')
        if min(staged.stat().st_mtime_ns, built.stat().st_mtime_ns) < newest.stat().st_mtime_ns:
            raise RuntimeError(f'{abi} native library is older than {newest}; rebuild native-ui')
        runtime = sdk / 'ndk' / NDK / 'toolchains/llvm/prebuilt/windows-x86_64/sysroot/usr/lib' / triple / 'libc++_shared.so'
        libraries[abi] = needed(sdk, staged, directory) + [runtime]
        for lib in libraries[abi]:
            if not lib.is_file():
                raise RuntimeError(f'Missing native library: {lib}')
        inputs.update([built, depfile, *dependencies])
    return libraries, sorted(inputs)


def verify_apk_features(apk, manifest, libraries, require_fcm=True):
    """Verify actual manifest, DEX and both ABI payloads, not receipt flags alone."""
    required = [
        'android.app.NativeActivity', 'com.riseon.cockdex.ClaudexApplication',
        'com.riseon.cockdex.NoticeService', 'com.riseon.cockdex.NoticeService$Restore',
        'com.riseon.cockdex.ClaudexApplication$NativeBubbleActivity',
        'com.riseon.cockdex.ClaudexApplication$NativeListBubble',
        'com.riseon.cockdex.BubbleGate', 'com.riseon.cockdex.QuestionActions',
        'com.riseon.cockdex.rust.NativeStatsWidgetV2',
        'com.riseon.cockdex.rust.NativeStatsWidgetV2$SessionsService',
        'com.riseon.cockdex.rust.NativeStatsWidgetV2$Maintenance',
        'com.riseon.cockdex.rust.NativeDocumentPickerActivity',
        'com.riseon.cockdex.rust.NativeNotificationClickActivity',
        'com.riseon.cockdex.rust.QrScannerActivity',
        'com.riseon.cockdex.NativeMediaActivity', 'com.riseon.cockdex.rust.NoticeSounds',
        'com.riseon.cockdex.rust.NativeCameraActivity', 'com.riseon.cockdex.rust.NativeGallery$Captures',
        'com.riseon.cockdex.rust.UpdateApkProvider',
    ]
    if require_fcm:
        required.extend(['com.riseon.cockdex.NativePushService',
                         'com.riseon.cockdex.NativePushService$Maintenance',
                         'com.google.firebase.provider.FirebaseInitProvider'])
    names = {('com.riseon.cockdex' + name if name.startswith('.') else name)
             for name in re.findall(r':name\([^)]*\)="([^"]+)"', manifest)}
    for name in required:
        if name not in names:
            raise RuntimeError(f'Required APK manifest component missing: {name}')
    if any(name.endswith('.MainActivity') for name in names):
        raise RuntimeError('Legacy launcher unexpectedly present')
    with zipfile.ZipFile(apk) as archive:
        dex = b''.join(archive.read(name) for name in archive.namelist() if re.fullmatch(r'classes\d*\.dex', name))
        classes = [name for name in required if name.startswith('com.riseon.')]
        classes.append('com.riseon.cockdex.rust.NativeQrBridge')
        classes.append('com.riseon.cockdex.NativeBubbleBridge')
        classes.append('com.riseon.cockdex.ConversationBrand')
        if require_fcm:
            classes.append('com.google.firebase.messaging.FirebaseMessagingService')
        for name in classes:
            if ('L' + name.replace('.', '/') + ';').encode() not in dex:
                raise RuntimeError(f'Required APK bytecode missing: {name}')
        if b'Landroid/webkit/WebView;' in dex:
            raise RuntimeError('Unexpected WebView bytecode reference in native APK')
        for abi in ABIS:
            native = archive.read(f'lib/{abi}/libclaudex_native_ui.so')
            symbols = ['NoticeService_poll', 'NoticeService_metrics', 'NativeBubbleBridge_request',
                       'NativeBubbleBridge_avatar']
            if require_fcm:
                symbols.extend(['NativePushService_fetch', 'NativePushService_register'])
            for symbol in symbols:
                if ('Java_com_riseon_cockdex_' + symbol).encode() + b'\0' not in native:
                    raise RuntimeError(f'Missing APK JNI entrypoint: {abi}/{symbol}')
            expected = {f'lib/{abi}/{lib.name}' for lib in libraries[abi]}
            actual = {name for name in archive.namelist() if name.startswith(f'lib/{abi}/') and name.endswith('.so')}
            # Firebase's pinned AndroidX DataStore dependency contributes this
            # library through AGP, independently of our cargo-ndk output.
            sdk_libraries = {f'lib/{abi}/libdatastore_shared_counter.so'} if require_fcm else set()
            if not expected.issubset(actual) or actual - expected - sdk_libraries:
                raise RuntimeError(f'APK native library inventory differs: {abi}')
            if any(archive.namelist().count(entry) != 1 for entry in actual):
                raise RuntimeError(f'Duplicate APK native library: {abi}')
            for lib in libraries[abi]:
                entry = f'lib/{abi}/{lib.name}'
                if archive.namelist().count(entry) != 1 or hashlib.sha256(archive.read(entry)).hexdigest() != sha(lib):
                    raise RuntimeError(f'Packaged JNI differs from current native bytes: {entry}')


def merge_manifest():
    ET.register_namespace('android', NS[1:-1])
    tree = ET.parse(ANDROID / 'native-production-manifest.xml')
    manifest = tree.getroot()
    manifest.attrib.pop('package', None)  # AGP namespace owns resource R.
    application = manifest.find('application')
    for overlay in (ANDROID / 'native-push-manifest.xml',):
        if not overlay.is_file():
            continue
        extra = ET.parse(overlay).getroot()
        for child in extra:
            if child.tag == 'application':
                application.attrib.update(child.attrib)
                for component in child:
                    name = component.get(NS + 'name')
                    existing = next((c for c in application if c.tag == component.tag and c.get(NS + 'name') == name), None)
                    if existing is not None:
                        application.remove(existing)
                    application.append(component)
            elif child.tag != 'uses-sdk':
                if not any(c.tag == child.tag and c.get(NS + 'name') == child.get(NS + 'name') for c in manifest):
                    manifest.append(child)
    services = [c for c in application.findall('service') if c.get(NS + 'name', '').endswith('NativePushService')]
    if len(services) != 1 or not any(a.get(NS + 'name') == 'com.google.firebase.MESSAGING_EVENT' for a in services[0].findall('./intent-filter/action')):
        raise RuntimeError('FCM NativePushService manifest overlay is missing or invalid')
    if services[0].get(NS + 'exported') != 'false':
        raise RuntimeError('FCM receiver must not be exported')
    target = APP / 'src/main/AndroidManifest.xml'
    target.parent.mkdir(parents=True, exist_ok=True)
    tree.write(target, encoding='utf-8', xml_declaration=True)


# The certificate every APK given to others was signed with.
RELEASE_CERT_SHA256 = '7da537215de5e2af1bfbaa0f91708fd3baa464dc832af17fba90368e5ff2d2a5'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--online', action='store_true')
    parser.add_argument('--signing-config', type=Path,
                        help='private signing.properties: builds the APK that is given to others')
    parser.add_argument('--client-config', type=Path, default=REPO / 'android/app/google-services.json')
    parser.add_argument('--timeout', type=int, default=600)
    args = parser.parse_args()
    kind = 'release' if args.signing_config else 'debug'
    ARTIFACTS.mkdir(parents=True, exist_ok=True)
    previous = [ARTIFACTS / name for name in ('receipt.json', 'assemble.log', 'merged-manifest.txt')]
    if any(path.is_file() for path in previous):
        history = ARTIFACTS / 'history' / str(time.time_ns())
        history.mkdir(parents=True)
        for path in previous:
            if path.is_file():
                shutil.copy2(path, history / path.name)
    version = int(re.search(r'(?m)^\s*versionCode\s+(\d+)$', (PROJECT / 'app.gradle').read_text('utf-8')).group(1))
    receipt = {'status': 'FAIL', 'version_code': version, 'renderer': 'Slint native', 'webview': False,
               'package': 'com.riseon.cockdex', 'token_requested': False, 'installed': False,
               'signing_mode': 'production' if args.signing_config else 'existing_debug', 'inputs': [], 'started_at': time.time()}
    receipt_path = ARTIFACTS / 'receipt.json'
    try:
        sdk = Path(os.environ.get('ANDROID_HOME') or Path(os.environ['LOCALAPPDATA']) / 'Android/Sdk')
        jdk = Path(os.environ.get('JAVA_HOME') or Path(os.environ['ProgramFiles']) / 'Android/Android Studio/jbr')
        env = os.environ.copy()
        env['JAVA_HOME'] = str(jdk)
        env['ANDROID_HOME'] = str(sdk)
        env['PATH'] = str(jdk / 'bin') + os.pathsep + env['PATH']
        libraries, native_inputs = verify_native_libraries(sdk)
        receipt['inputs'].extend({'path': str(path), 'sha256': sha(path), 'bytes': path.stat().st_size}
                                 for path in native_inputs)
        # Reject service-account documents; only public Android client config is accepted.
        config = json.loads(args.client_config.read_text('utf-8-sig'))
        clients = [c for c in config.get('client', []) if c.get('client_info', {}).get('android_client_info', {}).get('package_name') == 'com.riseon.cockdex']
        if config.get('type') == 'service_account' or 'private_key' in config or config.get('project_info', {}).get('project_id') != 'cockdex-riseon' or len(clients) != 1:
            raise RuntimeError('Expected canonical Firebase Android client config')
        copy(args.client_config, APP / 'google-services.json', receipt['inputs'])
        for stale in (APP / 'src/main/java', APP / 'src/main/jniLibs', APP / 'src/main/res'):
            # Only this packager's explicit ignored staging children may be reset.
            if stale.exists():
                if GENERATED.resolve() not in stale.resolve().parents:
                    raise RuntimeError('Staging path escaped isolated project')
                shutil.rmtree(stale)
        sources = JAVA_SOURCES + ['NativePushService.java']
        for name in sources:
            source = ANDROID / name
            # Keep a flat source staging tree; javac uses each declared package.
            copy(source, APP / 'src/main/java' / source.name, receipt['inputs'])
        resources = ANDROID / 'app/src/main/res'
        for resource in sorted(resources.rglob('*')):
            if resource.is_file():
                copy(resource, APP / 'src/main/res' / resource.relative_to(resources), receipt['inputs'])
        zxing = ANDROID / 'deps/zxing-core-3.5.4.jar'
        if sha(zxing) != ZXING_SHA:
            raise RuntimeError('Pinned ZXing dependency mismatch')
        copy(zxing, APP / 'libs' / zxing.name, receipt['inputs'])
        for abi, files in libraries.items():
            for lib in files:
                copy(lib, APP / 'src/main/jniLibs' / abi / lib.name, receipt['inputs'])
        merge_manifest()
        for manifest_input in ('native-production-manifest.xml', 'native-push-manifest.xml'):
            source = ANDROID / manifest_input
            receipt['inputs'].append({'path': str(source), 'sha256': sha(source), 'bytes': source.stat().st_size})
        wrapper_jar = REPO / 'android/gradle/wrapper/gradle-wrapper.jar'
        command = [str(jdk / 'bin/java.exe'), '-classpath', str(wrapper_jar), 'org.gradle.wrapper.GradleWrapperMain',
                   '--no-daemon', '--console=plain', '--stacktrace', '-p', str(PROJECT)]
        if not args.online:
            command.append('--offline')
        command.append(f':app:assemble{kind.capitalize()}')
        if args.signing_config:
            env['CLAUDEX_SIGNING_PROPERTIES'] = str(args.signing_config.resolve(strict=True))
        log = ARTIFACTS / 'assemble.log'
        with log.open('w', encoding='utf-8') as stream:
            result = subprocess.run(command, cwd=REPO, env=env, stdout=stream, stderr=subprocess.STDOUT,
                                    timeout=args.timeout, creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        receipt['gradle_exit_code'] = result.returncode
        receipt['build_log'] = str(log)
        if result.returncode:
            raise RuntimeError(f'Gradle failed; inspect {log}')
        apk = APP / f'build/outputs/apk/{kind}/app-{kind}.apk'
        bt = sdk / 'build-tools/36.1.0'
        verified = subprocess.run([str(jdk / 'bin/java.exe'), '-jar', str(bt / 'lib/apksigner.jar'), 'verify', '--verbose', '--print-certs', str(apk)],
                                  env=env, capture_output=True, text=True, timeout=60, check=True)
        cert = re.search(r'certificate SHA-256 digest: ([0-9a-fA-F]+)', verified.stdout)
        if not cert:
            raise RuntimeError('Signed APK has no verified certificate')
        expected = RELEASE_CERT_SHA256 if args.signing_config else hashlib.sha256(subprocess.run([str(jdk / 'bin/keytool.exe'), '-exportcert', '-keystore',
                                    str(Path.home() / '.android/debug.keystore'), '-alias', 'androiddebugkey',
                                    '-storepass', 'android'], capture_output=True, timeout=30, check=True).stdout).hexdigest()
        if expected != cert.group(1).lower():
            raise RuntimeError('APK certificate differs from the one it has to have')
        manifest = subprocess.run([str(bt / 'aapt2.exe'), 'dump', 'xmltree', str(apk), '--file', 'AndroidManifest.xml'],
                                  capture_output=True, text=True, timeout=30, check=True).stdout
        (ARTIFACTS / 'merged-manifest.txt').write_text(manifest, 'utf-8')
        verify_native_libraries(sdk)
        verify_apk_features(apk, manifest, libraries)
        for source in receipt['inputs']:
            if sha(Path(source['path'])) != source['sha256']:
                raise RuntimeError(f"Input changed during packaging: {source['path']}")
        output = ARTIFACTS / ('Claudex-android.apk' if args.signing_config else f'Claudex-native-fcm-{version}-debug.apk')
        shutil.copy2(apk, output)
        receipt.update(status='PASS', artifact=str(output), sha256=sha(output), bytes=output.stat().st_size,
                       signing_certificate_sha256=cert.group(1).lower(), fcm_manifest_verified=True,
                       fcm_bytecode_verified=True, webview_bytecode_present=False,
                       production_features_verified=True, cargo_freshness_verified=True,
                       runtime_delivery_verified=False)
        print(json.dumps({k: receipt[k] for k in ['status', 'artifact', 'sha256', 'bytes']}, indent=2))
    except Exception as error:
        receipt['error'] = str(error)
        raise
    finally:
        receipt['finished_at'] = time.time()
        temporary = receipt_path.with_suffix('.tmp')
        temporary.write_text(json.dumps(receipt, indent=2), 'utf-8')
        os.replace(temporary, receipt_path)


if __name__ == '__main__':
    main()
