"""Generate an offline Rust update manifest from verified, already-built release assets."""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib
import re
import subprocess
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parent
NAMES = {
    'windows-x64': 'Claudex-windows-x64.zip',
    'macos-arm64': 'Claudex-macos-arm64.zip',
    'macos-x64': 'Claudex-macos-x64.zip',
    'android': 'Claudex-android.apk',
}
VERSION = re.compile(r'(0|[1-9][0-9]{0,7})\.(0|[1-9][0-9]{0,7})\.(0|[1-9][0-9]{0,7})\Z')


def digest(path):
    value = hashlib.sha256()
    with path.open('rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            value.update(block)
    return value.hexdigest()


def command(argv):
    return subprocess.run(list(map(str, argv)), check=True, capture_output=True,
                          text=True, timeout=60,
                          creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0)).stdout


def desktop(path, target, version, windows_exe):
    with zipfile.ZipFile(path) as archive:
        names = archive.namelist()
        if len(names) != len(set(names)) or archive.testzip():
            raise ValueError('Corrupt ZIP or duplicate ZIP members')
        if target == 'windows-x64':
            if set(names) != {'Claudex.exe', 'desktop-relay/CodexDesktopRelay.exe', 'LICENSE', 'README.md'}:
                raise ValueError('Windows ZIP differs from package-windows.py layout')
            if windows_exe is None or not windows_exe.is_file():
                raise ValueError('Windows requires --windows-exe from the matching release build')
            if archive.read('Claudex.exe') != windows_exe.read_bytes():
                raise ValueError('Windows ZIP executable does not match --windows-exe')
            relay=windows_exe.with_name('claudex-desktop-relay.exe')
            if not relay.is_file() or archive.read('desktop-relay/CodexDesktopRelay.exe') != relay.read_bytes():
                raise ValueError('Windows relay does not match the companion release build')
            binary = archive.read('Claudex.exe')
            # The product version string table is emitted by build.rs, not the ZIP name.
            for field in ('ProductVersion', 'FileVersion'):
                key = (field + '\0').encode('utf-16le')
                at = binary.find(key)
                if at < 0 or binary.find(key, at + len(key)) >= 0:
                    raise ValueError('Missing or duplicate Claudex version resource')
                value = (at + len(key) + 3) & ~3
                if not binary.startswith((version + '\0').encode('utf-16le'), value):
                    raise ValueError('Claudex.exe version differs from manifest')
            pe = int.from_bytes(binary[60:64], 'little') if len(binary) >= 64 else -1
            if (binary[:2] != b'MZ' or pe < 64 or pe + 6 > len(binary)
                    or binary[pe:pe + 4] != b'PE\0\0'
                    or binary[pe + 4:pe + 6] != b'\x64\x86'):
                raise ValueError('Windows executable is not x64 PE')
        else:
            info = plistlib.loads(archive.read('Claudex.app/Contents/Info.plist'))
            if (info.get('CFBundleIdentifier') != 'com.riseon.cockdex.rust'
                    or info.get('CFBundleShortVersionString') != version
                    or info.get('CFBundleExecutable') != 'Claudex'):
                raise ValueError('macOS bundle identity/version does not match release')
            # Native thin Mach-O headers emitted by the existing macOS packaging script.
            binary = archive.read('Claudex.app/Contents/MacOS/Claudex')
            relay = archive.read('Claudex.app/Contents/Helpers/CodexDesktopRelay')
            cpu = 0x0100000C if target == 'macos-arm64' else 0x01000007
            if len(relay) < 8 or relay[:8] != binary[:8]:
                raise ValueError('macOS relay architecture does not match application')
            if len(binary) < 8 or binary[:4] != b'\xcf\xfa\xed\xfe' or int.from_bytes(binary[4:8], 'little') != cpu:
                raise ValueError('macOS executable architecture does not match target')


def android(path, version, args):
    if not args.aapt or not args.apksigner_jar or not args.android_signer_sha256:
        raise ValueError('Android requires --aapt, --apksigner-jar and --android-signer-sha256')
    expected = args.android_signer_sha256.lower().replace(':', '')
    if not re.fullmatch('[a-f0-9]{64}', expected):
        raise ValueError('Expected Android signer must be a SHA-256 certificate digest')
    badging = command([args.aapt, 'dump', 'badging', path])
    package = re.search(r"^package: name='([^']+)' versionCode='([0-9]+)' versionName='([^']+)'", badging, re.M)
    if not package or package[1] != 'com.riseon.cockdex' or package[3] != version or not 1 <= int(package[2]) <= 2100000000:
        raise ValueError('APK package/version is not the production release requested')
    if 'application-debuggable' in badging:
        raise ValueError('Debuggable APK refused')
    signed = command([args.java, '-jar', args.apksigner_jar, 'verify', '--verbose', '--print-certs', path])
    certs = re.findall(r'^Signer #\d+ certificate SHA-256 digest: ([a-fA-F0-9]+)$', signed, re.M)
    if len(certs) != 1 or certs[0].lower() != expected or re.search(r'CN\s*=\s*Android Debug', signed, re.I):
        raise ValueError('APK signer differs from the approved production certificate or is a debug key')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--version', required=True, help='Stable X.Y.Z, shared by every supplied asset')
    parser.add_argument('--package', action='append', required=True, metavar='TARGET=PATH')
    parser.add_argument('--output', type=Path, required=True, help='New Claudex-update.json file; never overwritten')
    parser.add_argument('--windows-exe', type=Path)
    parser.add_argument('--aapt', type=Path)
    parser.add_argument('--apksigner-jar', type=Path)
    parser.add_argument('--java', default='java')
    parser.add_argument('--android-signer-sha256')
    args = parser.parse_args(argv)
    try:
        if not VERSION.fullmatch(args.version):
            raise ValueError('Combined desktop/Android releases require stable X.Y.Z (no prerelease/build suffix)')
        cargo = tomllib.loads((ROOT / 'Cargo.toml').read_text(encoding='utf-8'))
        if cargo['package']['version'] != args.version:
            raise ValueError('Requested release version differs from Cargo.toml')
        if args.output.name != 'Claudex-update.json' or args.output.exists():
            raise ValueError('Output must be a new file named Claudex-update.json')
        packages = []
        seen = set()
        for entry in args.package:
            target, separator, value = entry.partition('=')
            if not separator or target not in NAMES or target in seen:
                raise ValueError('Unknown/duplicate target or malformed --package')
            seen.add(target)
            path = Path(value).resolve(strict=True)
            if not path.is_file() or path.name != NAMES[target] or not 0 < path.stat().st_size <= 512 * 1024 * 1024:
                raise ValueError('Asset name/size does not match updater contract')
            before = (path.stat().st_size, digest(path))
            if target == 'android':
                android(path, args.version, args)
            else:
                desktop(path, target, args.version, args.windows_exe)
            if before != (path.stat().st_size, digest(path)):
                raise ValueError('Asset changed during validation')
            packages.append(dict(target=target, name=path.name, sha256=before[1], size=before[0]))
        manifest = dict(schema=1, engine='rust', version=args.version, tag='v' + args.version,
                        packages=sorted(packages, key=lambda p: p['target']))
        payload = (json.dumps(manifest, indent=2, ensure_ascii=True) + '\n').encode('utf-8')
        if len(payload) > 128 * 1024:
            raise ValueError('Manifest exceeds updater limit')
        # Exclusive creation prevents accidental replacement of an existing release manifest.
        with args.output.open('xb') as stream:
            stream.write(payload)
        print(json.dumps(dict(manifest=str(args.output.resolve()), size=len(payload),
                              sha256=hashlib.sha256(payload).hexdigest(), packages=len(packages))))
    except (ValueError, OSError, KeyError, zipfile.BadZipFile, subprocess.SubprocessError) as error:
        parser.exit(1, 'Manifest not generated: ' + str(error) + '\n')


if __name__ == '__main__':
    main()
