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

    def test_dismissing_list_never_schedules_a_repost(self):
        app = (ANDROID / 'ClaudexApplication.java').read_text('utf-8')
        actions = (ANDROID / 'QuestionActions.java').read_text('utf-8')
        self.assertNotIn('keepList(', app + actions)
        self.assertNotIn('setDeleteIntent', body(app, 'postList'))
        self.assertIn('if ("cockdex-chats".equals(intent.getAction())) return;', actions)
        self.assertEqual(app.count('offerList('), 2)  # declaration plus fresh notification
        start = app.index('private void postNotice(String id,String title,String body,boolean question,String thread,String owner,String sourceKind,boolean incident)')
        offer = app.index('offerList(manager, owner)', start)
        self.assertIn('boolean listed = chatBubbleReady && offerList(manager, owner)', app)
        ready = app.index('chatBubbleReady = true;', start)
        self.assertIn('if (!incident && sessionId != null && Build.VERSION.SDK_INT >= 30)', app[start:ready])
        self.assertIn('setBubbleMetadata(', app[start:ready])
        self.assertLess(ready, offer)
        for guard in ('prefs.contains(seenKey)', 'openBubbles.containsKey', 'matchOtherTransport('):
            self.assertIn(guard, app[start:offer])
        self.assertIn('postList(getSystemService(NotificationManager.class), pairingOwner, true)', app)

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

    def test_only_adaptive_photo_compensates_the_system_viewport_and_extends_edge_pixels(self):
        adaptive = body(self.bridge, 'adaptiveAvatar')
        compose = body(self.bridge, 'avatarBitmap')
        self.assertRegex(compose, r'adaptive\s*\?\s*adaptiveAvatar\(custom,\s*edge\)\s*:\s*fullBleedAvatar\(custom,\s*edge\)')
        self.assertIn('ConversationBrand.contentGeometry(edge, true)', adaptive)
        self.assertIn('transform.setScale(content / source.getWidth(), content / source.getHeight())', adaptive)
        self.assertIn('transform.postTranslate(inset, inset)', adaptive)
        self.assertIn('image.setLocalMatrix(transform)', adaptive)
        self.assertEqual(adaptive.count('android.graphics.Shader.TileMode.CLAMP'), 2)
        self.assertIn('canvas.drawRect(0, 0, edge, edge, paint)', adaptive)
        for operation in ('clipPath', 'clipRect', 'drawCircle', 'drawColor', 'fullBleedAvatar'):
            self.assertNotIn(operation, adaptive)
        self.assertIn('ConversationBrand.contentGeometry(edge, adaptive)', compose)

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

    def test_cold_or_closed_chat_jni_miss_cannot_erase_authenticated_provider(self):
        avatar = body(self.bridge, 'avatarBitmap')
        brand = (ANDROID / 'ConversationBrand.java').read_text('utf-8')
        self.assertIn('ConversationBrand.rememberRendered(', avatar)
        self.assertNotIn('ConversationBrand.remember(', avatar)
        partial = body(brand, 'rememberKnown')
        self.assertIn('!brand.isEmpty() && remember(', partial)
        rendered = body(brand, 'rememberRendered')
        self.assertIn('if (brand.isEmpty()) return false', rendered)
        self.assertIn('store.contains(id)', rendered)
        remember = body(brand, 'remember')
        self.assertIn('edit.putString(id, brand)', remember)
        self.assertNotIn('edit.remove(id)', remember)
        app = (ANDROID / 'ClaudexApplication.java').read_text('utf-8')
        inventory = body(app, 'cacheNoticeSources')
        self.assertIn('ConversationBrand.remember(this, owner, thread, brand)', inventory)
        self.assertIn('row.has("app_owner")', inventory)
        self.assertIn('ConversationBrand.fromKind(row.optString("kind"))', inventory)
        self.assertIn('ConversationBrand.rememberKnown(this, owner, thread, brand)', app)
        self.assertIn('ConversationBrand.fromKind(sourceKind)', app)

    def test_refresh_covers_active_notifications_and_cached_closed_shortcuts_independently(self):
        refresh = body(self.bridge, 'refreshAllAvatars')
        self.assertIn('getActiveNotifications()', refresh)
        self.assertIn('FLAG_MATCH_CACHED', refresh)
        self.assertIn('sessions.add(id)', refresh)
        self.assertIn('finally { for (String id : sessions) refreshAvatar(app, id); }', refresh)
        self.assertIn('shortcut.startsWith("cockdex-chat-")', refresh)
        one = body(self.bridge, 'refreshAvatar')
        self.assertIn('.setIntent(intent)', one)
        self.assertIn('.setLongLived(true)', one)
        app = (ANDROID / 'ClaudexApplication.java').read_text('utf-8')
        listing = body(app, 'postList')
        self.assertNotIn('avatarIcon(', listing)
        self.assertNotIn('ConversationBrand', listing)
        self.assertIn('getIdentifier("ic_chat_list", "mipmap"', listing)
        icon = (ANDROID / 'app/src/main/res/mipmap-anydpi-v26/ic_chat_list.xml').read_text('utf-8')
        self.assertIn('@drawable/ic_chat_list_foreground', icon)
        self.assertNotIn('ic_claudex_foreground', icon)

    def test_widget_uses_same_authenticated_cache_and_exact_provider_kinds(self):
        widget = (ANDROID / 'app/src/main/java/com/riseon/cockdex/rust/NativeStatsWidgetV2.java').read_text('utf-8')
        self.assertIn('.conversationAppOwner(row.id)', widget)
        self.assertIn('app.cacheNoticeSources(owner, chats.toString())', widget)
        self.assertNotIn('c.optString("kind").startsWith("Claude")', widget)
        self.assertIn('(row.active || row.pending || row.unread || row.behind)', widget)


if __name__ == '__main__':
    unittest.main()
