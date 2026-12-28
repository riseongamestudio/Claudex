"""Native editor synchronization tests; no app/device, cargo or installed data access."""
from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import unittest

JAVA = Path(__file__).resolve().parents[2] / 'native-ui/vendor/slint-android/java/SlintAndroidJavaHelper.java'


def method(source, name):
    declaration = re.search(r'(?:(?:public|private|protected)\s+)?(?:static\s+)?[\w<>]+\s+'
                            + re.escape(name) + r'\([^)]*\)\s*\{', source)
    if declaration is None: raise AssertionError('Missing method: ' + name)
    opening = declaration.end() - 1
    depth = 1
    for pos in range(opening + 1, len(source)):
        if source[pos] == '{': depth += 1
        if source[pos] == '}': depth -= 1
        if depth == 0: return source[opening + 1:pos]
    raise AssertionError(name + ' is unclosed')


HARNESS = '''
public class ComposerSyncTest {
 static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
 public static void main(String[] args){
  ComposerSync s=new ComposerSync();
  check(s.select("first"),"new session");
  check(s.accepts(0),"initial text accepted without native edit");
  int first=s.edit();
  check(first>0,"first callback seq is positive");
  check(!s.accepts(first-1),"late draft must not replace native input");
  check(s.accepts(first),"latest acknowledged edit can accept explicit change");
  check(!s.select("first"),"same session echo does not reset edit fence");
  check(!s.accepts(0),"same-session echo cannot reset ack fence");
  int second=s.edit();
  check(second>first,"every edit advances sequence");
  check(!s.accepts(first),"earlier ack cannot replace second edit");
  check(s.select("second"),"session switch");
  check(s.accepts(0),"new session has independent initial fence");
  int third=s.edit();
  check(third>second,"sequence is global to helper, not per session");
  check(!s.accepts(second),"old-session ack cannot replace newer session edit");
  check(s.select(""),"hide session");
  check(s.session().isEmpty(),"hidden field cannot report edits to prior chat");
  check(s.select("first"),"reopen");
  check(s.edit()>third,"hide/reopen must not reset sequence");
 }
}
'''


class NativeComposerContractTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = JAVA.read_text('utf-8')

    def test_ack_and_session_fences_execute_in_java(self):
        jdk = Path(os.environ.get('JAVA_HOME', r'C:\Program Files\Android\Android Studio\jbr')) / 'bin'
        javac = str(jdk / ('javac.exe' if os.name == 'nt' else 'javac'))
        java = str(jdk / ('java.exe' if os.name == 'nt' else 'java'))
        if not Path(javac).is_file(): javac, java = shutil.which('javac'), shutil.which('java')
        self.assertTrue(javac and java, 'JDK needed for real sync test')
        sync = 'final class ComposerSync {' + self.source.split('final class ComposerSync {', 1)[1].split(
            '\npublic class SlintAndroidJavaHelper', 1)[0]
        with tempfile.TemporaryDirectory(prefix='claudex-native-composer-test-') as raw:
            directory = Path(raw)
            (directory / 'ComposerSync.java').write_text(sync, encoding='utf-8')
            (directory / 'ComposerSyncTest.java').write_text(HARNESS, encoding='utf-8')
            compiled = subprocess.run([javac, '--release', '8', '-d', raw, *map(str, directory.glob('*.java'))],
                                      capture_output=True, text=True, timeout=20)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            checked = subprocess.run([java, '-cp', raw, 'ComposerSyncTest'], capture_output=True, text=True, timeout=5)
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)

    def test_native_widget_owns_text_selection_and_ime(self):
        native = self.source.split('private final class NativeComposer extends android.widget.EditText {', 1)[1].split(
            '\n    public SlintAndroidJavaHelper(', 1)[0]
        for token in ['TYPE_TEXT_FLAG_MULTI_LINE', 'IME_FLAG_NO_ENTER_ACTION', 'IME_FLAG_NO_EXTRACT_UI',
                      'COMPLEX_UNIT_DIP, 15', 'Gravity.CENTER_VERTICAL | Gravity.START',
                      'setSingleLine(false)', 'setHorizontallyScrolling(false)']:
            self.assertIn(token, native)
        # Only rich-content paste is wrapped. Native IME edits and caret motions are untouched.
        connection = method(native, 'onCreateInputConnection')
        for token in ['setComposingText(', 'setSelection(', 'deleteSurroundingText(', 'commitText(']:
            self.assertNotIn(token, connection)
        for token in ['onSelectionChanged(', 'onDraw(', 'dispatchTouchEvent(']:
            self.assertNotIn(token, native)

    def test_ime_and_context_paste_keep_shared_uri_lifetime(self):
        native = self.source.split('private final class NativeComposer', 1)[1].split(
            '\n    public SlintAndroidJavaHelper(', 1)[0]
        self.assertIn('InputConnectionWrapper(original, false)', native)
        self.assertIn('content.requestPermission()', native)
        self.assertIn('content::releasePermission', native)
        self.assertIn('PastedFiles.take(getContext()', method(native, 'commitContent'))
        context = method(native, 'onTextContextMenuItem')
        self.assertIn('android.R.id.pasteAsPlainText', context)
        self.assertIn('PastedFiles.take(getContext(), files, null)', context)
        self.assertIn('return super.onTextContextMenuItem(id)', context)

    def test_sync_preserves_echo_selection_and_composition(self):
        update = method(self.source, 'set_composer')
        self.assertIn('mComposerSync.accepts(ack)', update)
        self.assertIn('!editable.toString().equals(value)', update)
        self.assertIn('(!composing || value.isEmpty())', update)
        self.assertIn('mComposerApplying = true', update)
        self.assertIn('mComposerApplying = false', update)
        self.assertIn('Math.min(start, size)', update)
        self.assertIn('Math.min(end, size)', update)
        self.assertIn('composerEdited(mComposerSync.session(), text.toString(), mComposerSync.edit())', self.source)

    def test_only_focus_request_or_native_touch_opens_keyboard(self):
        update = method(self.source, 'set_composer')
        focus = update.index('if (mComposerFocus != focus)')
        self.assertGreater(update.index('showSoftInput(mComposer, 0)'), focus)
        self.assertNotIn('requestFocus()', update[:focus])
        self.assertIn('if (composerShown()) return', method(self.source, 'show_keyboard'))
        self.assertIn('if (composerShown() && mComposer.hasFocus())', method(self.source, 'hide_keyboard'))
        self.assertIn('composerTouched()', method(self.source, 'touched'))
        self.assertIn('keyboardClosed()', method(self.source, 'composerKeyboardInsets'))

    def test_embedded_reading_menu_has_no_invisible_overflow_hitbox(self):
        source = self.source
        show = method(source, 'showActionMenu')
        self.assertIn('isLaunchedFromBubble()', show)
        self.assertIn('mReadingText != null', show)
        self.assertIn('ActionMode.TYPE_FLOATING', show)
        bubble = method(source, 'showBubbleMenu')
        self.assertIn('android.widget.Toolbar', bubble)
        self.assertIn('new PopupWindow(bar, width, height, false)', bubble)
        self.assertIn('mBubbleMenu.update(x, y, width, height)', bubble)
        self.assertIn('mBubbleMenu.dismiss()', method(source, 'finishActionMenu'))

    def test_editor_owns_a_window_local_surface_without_density_rescaling(self):
        place = method(self.source, 'placeComposer')
        self.assertIn('TYPE_APPLICATION, flags', place)
        self.assertNotIn('TYPE_APPLICATION_PANEL', place)
        self.assertIn('mActivity.getWindowManager().addView', place)
        self.assertIn('mComposerWidth, mComposerHeight, mComposerX, mComposerY', place)
        self.assertIn('FLAG_NOT_TOUCH_MODAL', place)
        self.assertIn('startActionModeForChild(this, callback, type)', self.source)
        self.assertIn('mComposer.finishSelection()', method(self.source, 'hide_action_menu'))
        self.assertNotIn('TYPE_APPLICATION_OVERLAY', place)
        self.assertNotIn('density', place)
        self.assertNotIn('addContentView(mComposer', self.source)


if __name__ == '__main__': unittest.main()
