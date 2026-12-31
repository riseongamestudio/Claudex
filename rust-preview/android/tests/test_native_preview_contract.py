"""No install, SDK or Firebase config needed. Exercise both manifest variants."""
from pathlib import Path
import io
import zipfile
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET

ANDROID = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ANDROID))
from package_native_fcm import (APPLICATION_ID, NS, PREVIEW_ID, dex_payload, merge_manifest,
                                verify_package_identity)


def merged(path, preview):
    merge_manifest(path, preview)
    return ET.parse(path / 'src/main/AndroidManifest.xml').getroot().find('application')


def attrs(node, name):
    return [item.get(NS + name) for item in node if item.get(NS + name)]


def aapt(app, package):
    rows = [f'    A: package="{package}"']
    for field in ('authorities', 'taskAffinity', 'name'):
        rows.extend(f'    A: android:{field}(0x01010018)="{value}"' for value in attrs(app, field))
    return '\n'.join(rows)


class DexLayoutTests(unittest.TestCase):
    @staticmethod
    def fixture(*names, size=112):
        payload = bytearray(112)
        payload[:8] = b'dex\n039\x00'
        payload[32:36] = size.to_bytes(4, 'little')
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as archive:
            for name in names:
                archive.writestr(name, payload)
        with zipfile.ZipFile(data) as archive:
            return dex_payload(archive)

    def test_rejects_missing_primary_and_gaps(self):
        for names in [(), ('classes2.dex',), ('classes.dex', 'classes3.dex'), ('classes1.dex',)]:
            with self.subTest(names=names), self.assertRaisesRegex(RuntimeError, 'primary'):
                self.fixture(*names)

    def test_rejects_bad_dex_size(self):
        with self.assertRaisesRegex(RuntimeError, 'size'):
            self.fixture('classes.dex', size=999)

    def test_accepts_primary_and_contiguous_multidex(self):
        self.assertEqual(len(self.fixture('classes.dex')), 112)
        self.assertEqual(len(self.fixture('classes2.dex', 'classes.dex')), 224)


class NativePreviewContractTests(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.main = merged(Path(root.name) / 'app', False)
        self.preview = merged(Path(root.name) / 'preview', True)

    def test_preview_keeps_all_launcher_and_chat_components_with_distinct_data(self):
        self.assertNotEqual(APPLICATION_ID, PREVIEW_ID)
        self.assertEqual(self.preview.get(NS + 'allowBackup'), 'false')
        self.assertEqual(self.preview.get(NS + 'label'), 'Claudex Preview')
        self.assertEqual(self.main.get(NS + 'label'), 'Claudex')
        for kind in ('activity', 'provider', 'service', 'receiver'):
            def names(app):
                return {APPLICATION_ID + val if val.startswith('.') else val
                        for val in (node.get(NS + 'name') for node in app.findall(kind))
                        if 'NativePushService' not in val}
            self.assertEqual(names(self.main), names(self.preview))
        self.assertIn('android.app.NativeActivity', attrs(self.preview, 'name'))
        self.assertIn(APPLICATION_ID + '.NativeMediaActivity', attrs(self.preview, 'name'))
        self.assertFalse(any(name.startswith('.') for name in attrs(self.preview, 'name')))
        self.assertNotIn('NativePushService', ET.tostring(self.preview, encoding='unicode'))
        self.assertIn('NativePushService', ET.tostring(self.main, encoding='unicode'))
        for key, count in [('authorities', 4), ('taskAffinity', 6)]:
            old, new = attrs(self.main, key), attrs(self.preview, key)
            self.assertEqual(len(old), count)
            self.assertEqual(new, [PREVIEW_ID + value[len(APPLICATION_ID):] for value in old])
            self.assertTrue(set(old).isdisjoint(new))

    def test_preview_rejects_shared_authorities_tasks_and_firebase_after_merge(self):
        raw = aapt(self.preview, PREVIEW_ID)
        verify_package_identity(raw, True)
        verify_package_identity(aapt(self.main, APPLICATION_ID), False)
        for name in ('capture', 'updates', 'bubble', 'sounds', 'bubbles'):
            with self.subTest(name=name), self.assertRaises(RuntimeError):
                verify_package_identity(raw.replace(PREVIEW_ID + '.' + name + '"',
                                                    APPLICATION_ID + '.' + name + '"'), True)
        for suffix in ('android.permission.REQUEST_INSTALL_PACKAGES', 'NativePushService', 'com.google.firebase.provider.FirebaseInitProvider',
                       'com.google.android.c2dm.permission.RECEIVE',
                       'A: android:authorities(0x01010018)="com.riseon.cockdex.extra"'):
            with self.subTest(extra=suffix), self.assertRaises(RuntimeError):
                verify_package_identity(raw + '\n' + suffix, True)
        with self.assertRaises(RuntimeError):
            verify_package_identity(raw, False)
        with self.assertRaises(RuntimeError):
            verify_package_identity(aapt(self.main, APPLICATION_ID), True)

    def test_push_and_production_signing_are_not_preview_options(self):
        for flag in ('--client-config', '--signing-config', '--release'):
            result = subprocess.run([sys.executable, '-B', str(ANDROID / 'package_native_preview.py'),
                                     flag, 'unused'], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn('unrecognized arguments', result.stderr)

    def test_local_providers_use_runtime_package(self):
        gate = (ANDROID / 'BubbleGate.java').read_text('utf8')
        owner = (ANDROID / 'ClaudexApplication.java').read_text('utf8')
        self.assertIn('context.getPackageName() + ".bubble"', gate)
        self.assertEqual(gate.count('.call(here(context),'), 3)
        self.assertEqual(owner.count('getPackageName() + ".sounds/'), 2)
        for code in (gate, owner):
            self.assertNotIn('content://com.riseon.cockdex', code)


if __name__ == '__main__':
    unittest.main()
