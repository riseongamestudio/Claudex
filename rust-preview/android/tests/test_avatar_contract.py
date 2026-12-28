"""Source/API regression guard; no app install, device or pairing access.

Pixel rendering on Android/ColorOS remains a runtime check. These guard the
actual factory and draw calls that previously caused the double-mask defect.
"""
from pathlib import Path
import re
import unittest

ANDROID = Path(__file__).resolve().parent.parent


def body(source, method):
    match = re.search(r'\b' + re.escape(method) + r'\([^)]*\)\s*(?:throws [^{]+)?\{', source)
    if match is None:
        raise AssertionError('Missing method: ' + method)
    start = match.end()
    depth = 1
    for i in range(start, len(source)):
        if source[i] == '{': depth += 1
        if source[i] == '}': depth -= 1
        if depth == 0: return source[start:i]
    raise AssertionError('Unclosed method: ' + method)


class AvatarContractTests(unittest.TestCase):
    def setUp(self):
        self.bridge = (ANDROID / 'NativeBubbleBridge.java').read_text('utf-8')

    def test_regular_notification_and_adaptive_shortcut_factories_are_distinct(self):
        adaptive = body(self.bridge, 'avatarIcon')
        ordinary = body(self.bridge, 'notificationAvatarIcon')
        self.assertIn('Icon.createWithAdaptiveBitmap(', adaptive)
        self.assertIn('Icon.createWithBitmap(', ordinary)
        self.assertNotIn('Adaptive', ordinary)
        self.assertRegex(ordinary, r'avatarBitmap\(context,\s*session,\s*title,\s*false\)')
        self.assertRegex(adaptive, r'avatarBitmap\(context,\s*session,\s*title,\s*true\)')

    def test_custom_image_is_not_preclipped_or_put_on_a_backing_tile(self):
        custom = body(self.bridge, 'customAvatar')
        compose = body(self.bridge, 'fullBleedAvatar')
        for operation in ('clipPath', 'clipRect', 'addCircle', 'drawCircle', 'drawColor'):
            self.assertNotIn(operation, custom)
            self.assertNotIn(operation, compose)
        self.assertIn('new android.graphics.Rect(0, 0, edge, edge)', compose)
        self.assertIn('canvas.drawBitmap(source, null,', compose)
        self.assertIn('return result;', custom)

    def test_chat_group_identifies_the_app_without_changing_the_children(self):
        app = (ANDROID / 'ClaudexApplication.java').read_text('utf-8')
        summary = body(app, 'updateChatSummary')
        self.assertIn('.setSmallIcon(notificationIcon())', summary)
        self.assertIn('.setColor(0xff807b76)', summary)
        self.assertIn('.setGroupSummary(true)', summary)
        self.assertIn('Notification.GROUP_ALERT_CHILDREN', summary)
        self.assertIn('if (count >= 2)', summary)
        self.assertIn('Notification.FLAG_GROUP_SUMMARY', summary)
        self.assertNotIn('manager.cancel(', summary)
        self.assertEqual(app.count('.setGroup(CHAT_NOTICES)'), 2)
        self.assertIn('main.postDelayed(refreshChatSummary', app)

    def test_person_and_refresh_use_regular_bitmap_shortcut_uses_adaptive(self):
        app = (ANDROID / 'ClaudexApplication.java').read_text('utf-8')
        shortcut = body(app, 'chatShortcut')
        self.assertIn('Icon avatar = NativeBubbleBridge.avatarIcon(', shortcut)
        self.assertIn('.setIcon(NativeBubbleBridge.notificationAvatarIcon(', shortcut)
        self.assertIn('.setIcon(avatar).setIntent(bubble)', shortcut)
        refresh = body(self.bridge, 'refreshNotices')
        self.assertIn('notificationAvatarIcon(app, session, title.toString())', refresh)
        self.assertIn('builder.setLargeIcon(icon)', refresh)
        self.assertIn('builder.setLargeIcon(NativeBubbleBridge.notificationAvatarIcon(', app)
        self.assertIn('.setLargeIcon(sender.getIcon())', app)
        self.assertNotIn('= avatarIcon(', refresh)
        self.assertRegex(self.bridge, r'android\.app\.Person\[\] people=.*?setIcon\(notificationAvatarIcon\(')


if __name__ == '__main__':
    unittest.main()
