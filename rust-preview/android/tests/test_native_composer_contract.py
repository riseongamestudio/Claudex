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

    def run_java(self, main, files):
        jdk = Path(os.environ.get('JAVA_HOME', r'C:\Program Files\Android\Android Studio\jbr')) / 'bin'
        javac = str(jdk / ('javac.exe' if os.name == 'nt' else 'javac'))
        java = str(jdk / ('java.exe' if os.name == 'nt' else 'java'))
        if not Path(javac).is_file(): javac, java = shutil.which('javac'), shutil.which('java')
        self.assertTrue(javac and java, 'JDK needed for real sync test')
        with tempfile.TemporaryDirectory(prefix='claudex-native-composer-test-') as raw:
            directory = Path(raw)
            for name, body in files.items():
                (directory / name).write_text(body, encoding='utf-8')
            compiled = subprocess.run([javac, '--release', '8', '-encoding', 'UTF-8', '-d', raw, *map(str, directory.glob('*.java'))],
                                      capture_output=True, text=True, timeout=20)
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            checked = subprocess.run([java, '-cp', raw, main], capture_output=True, text=True, timeout=5)
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)

    def test_ack_and_session_fences_execute_in_java(self):
        sync = 'final class ComposerSync {' + self.source.split('final class ComposerSync {', 1)[1].split(
            '\npublic class SlintAndroidJavaHelper', 1)[0]
        self.run_java('ComposerSyncTest', {'ComposerSync.java': sync, 'ComposerSyncTest.java': HARNESS})

    def test_real_editor_keyboard_callbacks_under_back_and_window_focus(self):
        native = self.source.split('private final class NativeComposer', 1)[1].split(
            '\n    public SlintAndroidJavaHelper(', 1)[0]
        template = Path(__file__).with_name('keyboard_test.java.in').read_text('utf-8')
        for key in re.findall(r'/\*@(\w+)\*/', template):
            if key == 'showIme':
                implementation = native.split('final Runnable showIme = () -> {', 1)[1].split(
                    '\n        };', 1)[0]
            else:
                owner = self.source if key in (
                    'composerShown', 'activateComposer', 'composerKeyboardInsets', 'composerFocused',
                    'show_keyboard', 'showSlintKeyboard', 'hide_keyboard') else native
                implementation = method(owner, key)
            template = template.replace('/*@' + key + '*/', implementation)
        self.run_java('KeyboardTest', {'KeyboardTest.java': template})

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
        self.assertGreater(update.index('mComposer.requestKeyboard()'), focus)
        self.assertNotIn('showSoftInput(', update)
        self.assertNotIn('requestFocus()', update[:focus])
        self.assertIn('if (mEditing || composerFocused())', method(self.source, 'hide_keyboard'))
        self.assertIn('composerTouched()', method(self.source, 'touched'))
        self.assertIn('keyboardClosed()', method(self.source, 'composerKeyboardInsets'))

    def test_inline_answer_can_own_ime_beside_visible_native_editor(self):
        for name in ('show_keyboard', 'set_imm_data'):
            self.assertNotIn('if (composerShown())', method(self.source, name))
        self.assertIn('if (mEditing) mInputView.hideCursor()', method(self.source, 'set_composer'))
        self.assertIn('if (focused && mSlintKeyboardPending)', method(self.source, 'attachInputView'))
        self.assertIn('mInputView.post(this::showSlintKeyboard)', method(self.source, 'attachInputView'))
        self.assertIn('if (mEditing) mComposer.keyboardClosed()', method(self.source, 'show_keyboard'))
        place = method(self.source, 'placeComposer')
        self.assertRegex(place, r'SOFT_INPUT_ADJUST_NOTHING\s*\|\s*WindowManager.LayoutParams.SOFT_INPUT_STATE_UNCHANGED')
        self.assertIn('mSlintKeyboardPending = false', method(self.source, 'touched'))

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

    def test_native_editor_tracks_the_surface_within_its_task(self):
        # Measured on Redmi. The decor and the panel did not share an origin in
        # landscape. A bubble's non-zero task origin must not be added twice.
        test = r"""
final class PositionTest {
    static class Build { static class VERSION { static int SDK_INT = 33; } }
    static class Rect {
        int left, top, w, h;
        int width() { return w; }
        int height() { return h; }
    }
    static class View {
        int x, y, w, h;
        boolean attached = true;
        boolean isAttachedToWindow() { return attached; }
        int getWidth() { return w; }
        int getHeight() { return h; }
        void getLocationOnScreen(int[] a) { a[0] = x; a[1] = y; }
    }
    final View root = new View();
    View rootView() { return root; }
    final PositionTest mActivity = this;
    boolean split;
    boolean isInMultiWindowMode() { return split; }
    final int[] mDecorPosition = new int[2];
    int mSurfaceX, mSurfaceY;
    boolean locateComposerSurface(Rect task) { /*@locate*/ }
    void expect(int l, int t, int w, int h, int x, int y, int rw, int rh, int dx, int dy) {
        Rect task = new Rect();
        task.left=l; task.top=t; task.w=w; task.h=h;
        root.x=x; root.y=y; root.w=rw; root.h=rh;
        boolean moved = dx != mSurfaceX || dy != mSurfaceY;
        if (locateComposerSurface(task) != moved || mSurfaceX != dx || mSurfaceY != dy)
            throw new AssertionError("surface not aligned with task " + dx + "," + dy);
        if (locateComposerSurface(task)) throw new AssertionError("unstable origin");
    }
    void run() {
        expect(0,0,2400,1080, 93,0,2307,1080, 93,0);
        expect(0,0,2400,1080, 0,0,2307,1080, 0,0);
        expect(0,0,1080,2400, 0,0,1080,2400, 0,0);
        expect(44,339,992,1760, 0,0,992,1760, 0,0);
        expect(44,339,992,1760, 44,339,992,1760, 0,0);
        expect(44,339,992,1760, 88,500,992,1760, 0,0);
        expect(44,339,992,1760, 54,360,982,1739, 10,21);
        Build.VERSION.SDK_INT = 29;
        expect(0,0,2307,1080, 93,0,2307,1080, 93,0);
        split = true;
        expect(0,0,1100,1080, 1300,0,1100,1080, 0,0);
        Build.VERSION.SDK_INT = 27;
        expect(0,0,1100,1080, 1300,0,1100,1080, 0,0);
    }
    public static void main(String[] args) { new PositionTest().run(); }
}"""
        self.run_java('PositionTest', {'PositionTest.java': test.replace(
            '/*@locate*/', method(self.source, 'locateComposerSurface'))})
        self.assertIn('locateComposerSurface(metrics.getBounds())', method(self.source, 'dispatchInsets'))
        self.assertIn('locateComposerSurface(get_view_rect())', method(self.source, 'attachInputView'))

    def test_editor_owns_a_window_local_surface_without_density_rescaling(self):
        place = method(self.source, 'placeComposer')
        self.assertIn('TYPE_APPLICATION, flags', place)
        self.assertNotIn('TYPE_APPLICATION_PANEL', place)
        self.assertIn('mActivity.getWindowManager().addView', place)
        self.assertIn('int x = mComposerX + mSurfaceX;', place)
        self.assertIn('int y = mComposerY + mSurfaceY;', place)
        self.assertIn('mPanel.x == x && mPanel.y == y', place)
        self.assertIn('mComposerWidth, mComposerHeight, x, y', place)
        self.assertIn('FLAG_NOT_TOUCH_MODAL', place)
        self.assertIn('startActionModeForChild(this, callback, type)', self.source)
        self.assertIn('mComposer.finishSelection()', method(self.source, 'hide_action_menu'))
        self.assertNotIn('TYPE_APPLICATION_OVERLAY', place)
        self.assertNotIn('density', place)
        self.assertNotIn('addContentView(mComposer', self.source)


if __name__ == '__main__': unittest.main()
