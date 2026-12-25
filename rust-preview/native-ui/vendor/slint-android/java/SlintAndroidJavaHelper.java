// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

// cSpell:ignore drawables javahelper Spannable tbstart tbend

package dev.slint.android;

import android.animation.ValueAnimator;
import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.res.Configuration;
import android.content.res.TypedArray;
import android.graphics.Insets;
import android.graphics.PorterDuff;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.provider.Settings;
import android.text.Editable;
import android.text.Selection;
import android.text.SpannableStringBuilder;
import android.util.Log;
import android.view.ActionMode;
import android.view.Gravity;
import android.view.Menu;
import android.view.MenuItem;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.WindowInsetsController;
import android.view.WindowMetrics;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.PopupWindow;
import android.window.OnBackInvokedDispatcher;
import java.util.List;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;

class InputHandle extends ImageView {
    // The ids that callback_move_cursor_handle in javahelper.rs expects.
    static final int CURSOR = 0;
    static final int SELECTION_START = 1;
    static final int SELECTION_END = 2;

    private final SlintInputView mRootView;
    private final PopupWindow mPopupWindow;
    private final int mId;
    private final int mOffsetX;
    private int mCursorX;
    private int mCursorY;
    private float mPressedX;
    private float mPressedY;

    public InputHandle(SlintInputView rootView, int id) {
        super(rootView.getContext());
        mRootView = rootView;
        mId = id;
        Context ctx = rootView.getContext();
        mPopupWindow = new PopupWindow(ctx, null, android.R.attr.textSelectHandleWindowStyle);
        mPopupWindow.setSplitTouchEnabled(true);
        mPopupWindow.setClippingEnabled(false);
        int attr;
        int offsetQuarters;
        switch (id) {
            case SELECTION_START:
                attr = android.R.attr.textSelectHandleLeft;
                offsetQuarters = 3;
                break;
            case SELECTION_END:
                attr = android.R.attr.textSelectHandleRight;
                offsetQuarters = 1;
                break;
            default:
                attr = android.R.attr.textSelectHandle;
                offsetQuarters = 2;
                break;
        }
        TypedArray a = ctx.getTheme().obtainStyledAttributes(new int[] { attr });
        Drawable drawable = a.getDrawable(0);
        a.recycle();
        int width = drawable.getIntrinsicWidth();
        mOffsetX = offsetQuarters * width / 4;
        mPopupWindow.setWidth(width);
        mPopupWindow.setHeight(drawable.getIntrinsicHeight());
        setImageDrawable(drawable);
        mPopupWindow.setContentView(this);
    }

    @Override
    public boolean onTouchEvent(MotionEvent ev) {
        switch (ev.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                mPressedX = ev.getRawX() - mCursorX;
                mPressedY = ev.getRawY() - mCursorY;
                break;
            case MotionEvent.ACTION_MOVE:
                mRootView.finishActionMenu();
                SlintAndroidJavaHelper.moveCursorHandle(mId, Math.round(ev.getRawX() - mPressedX),
                        Math.round(ev.getRawY() - mPressedY));
                break;
        }
        return true;
    }

    public void setPosition(int x, int y) {
        mCursorX = x;
        mCursorY = y;
        x -= mOffsetX;

        if (mPopupWindow.isShowing()) {
            mPopupWindow.update(x, y, -1, -1);
        } else {
            mPopupWindow.showAtLocation(mRootView, Gravity.NO_GRAVITY, x, y);
        }
    }

    public void hide() {
        mPopupWindow.dismiss();
    }

    public void setHandleColor(int color) {
        // ImageView mutates the drawable before applying the filter, so other drawables
        // of the same resource keep their color.
        setColorFilter(color, PorterDuff.Mode.SRC_IN);
    }
}

/** Claudex: copies pasted content into the app's private files. */
final class PastedFiles {
    private static final long MOST = 2L * 1024L * 1024L * 1024L;

    static java.util.List<android.net.Uri> of(Context context, ClipData clip) {
        java.util.List<android.net.Uri> files = new java.util.ArrayList<>();
        for (int at = 0; at < clip.getItemCount() && files.size() < 6; at++) {
            android.net.Uri uri = clip.getItemAt(at).getUri();
            if (uri != null && "content".equals(uri.getScheme())) {
                files.add(uri);
            }
        }
        return files;
    }

    static void take(Context context, java.util.List<android.net.Uri> files, Runnable after) {
        android.content.ContentResolver resolver = context.getApplicationContext().getContentResolver();
        java.io.File root = new java.io.File(context.getFilesDir(), "native-picker");
        new Thread(() -> {
            for (android.net.Uri uri : files) {
                String path = "";
                try {
                    path = copy(resolver, uri, root);
                } catch (Exception unread) {
                    Log.w("slint", "Failed to read pasted content", unread);
                }
                SlintAndroidJavaHelper.pasted(path);
            }
            if (after != null) {
                after.run();
            }
        }, "claudex-paste").start();
    }

    private static String copy(android.content.ContentResolver resolver, android.net.Uri uri, java.io.File root)
            throws java.io.IOException {
        java.io.File folder = new java.io.File(root, java.util.UUID.randomUUID().toString());
        if (!folder.mkdirs()) {
            throw new java.io.IOException("no private folder");
        }
        java.io.File file = new java.io.File(folder, name(resolver, uri));
        boolean whole = false;
        try (java.io.InputStream in = resolver.openInputStream(uri);
                java.io.OutputStream out = new java.io.FileOutputStream(file)) {
            if (in == null) {
                throw new java.io.IOException("no content");
            }
            byte[] part = new byte[64 * 1024];
            long total = 0;
            for (int count; (count = in.read(part)) >= 0; total += count) {
                if (total > MOST) {
                    throw new java.io.IOException("too large");
                }
                out.write(part, 0, count);
            }
            whole = total > 0;
            if (!whole) {
                throw new java.io.IOException("empty");
            }
        } finally {
            if (!whole) {
                file.delete();
                folder.delete();
            }
        }
        return file.getAbsolutePath();
    }

    private static String name(android.content.ContentResolver resolver, android.net.Uri uri) {
        String name = null;
        try (android.database.Cursor row = resolver.query(uri,
                new String[] { android.provider.OpenableColumns.DISPLAY_NAME }, null, null, null)) {
            if (row != null && row.moveToFirst()) {
                name = row.getString(0);
            }
        } catch (RuntimeException unnamed) {
            // Some providers know no names.
        }
        name = name == null ? "" : name.replaceAll("[\\p{Cntrl}/\\\\]", "").trim();
        if (name.isEmpty() || name.startsWith(".")) {
            name = "pasted";
        }
        if (name.length() > 100) {
            name = name.substring(name.length() - 100);
        }
        // The ending is what tells a picture from a film.
        String type = resolver.getType(uri);
        String ending = type == null ? null
                : android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(type);
        return name.indexOf('.') < 0 && ending != null ? name + "." + ending : name;
    }
}

class SlintInputView extends View {
    private String mText = "";
    private int mCursorPosition = 0;
    private int mAnchorPosition = 0;
    private int mInputType = EditorInfo.TYPE_CLASS_TEXT;
    private int mInBatch = 0;
    private boolean mPending = false;
    private boolean mHasPreedit = false;
    private SlintEditable mEditable;

    private InputHandle mCursorHandle;
    private InputHandle mLeftHandle;
    private InputHandle mRightHandle;
    private Integer mHandleColor;
    private final Rect mSelectionRect = new Rect();
    private ActionMode mCurrentActionMode;
    private boolean mActionMenuDeferred = false;
    // Claudex: the handles belong to a selection in text that cannot be edited.
    private boolean mReading = false;

    // The ids that callback_popup_menu_action in javahelper.rs expects.
    private static final int MENU_CUT = 0;
    private static final int MENU_COPY = 1;
    private static final int MENU_PASTE = 2;
    private static final int MENU_SELECT_ALL = 3;

    private class SlintEditable extends SpannableStringBuilder {
        public SlintEditable() {
            super(mText);
        }

        @Override
        public SpannableStringBuilder replace(int start, int end, CharSequence tb, int tbstart, int tbend) {
            super.replace(start, end, tb, tbstart, tbend);
            hideCursor();
            if (mInBatch == 0) {
                update();
            } else {
                mPending = true;
            }
            return this;
        }

        public void update() {
            mPending = false;
            mText = toString();
            mCursorPosition = Selection.getSelectionStart(this);
            mAnchorPosition = Selection.getSelectionEnd(this);
            int composingStart = BaseInputConnection.getComposingSpanStart(this);
            int composingEnd = BaseInputConnection.getComposingSpanEnd(this);
            mHasPreedit = composingStart != composingEnd;
            SlintAndroidJavaHelper.updateText(mText, mCursorPosition, mAnchorPosition, composingStart, composingEnd);
        }

        public void updateSelection() {
            int cursorPosition = Selection.getSelectionStart(this);
            int anchorPosition = Selection.getSelectionEnd(this);
            int composingStart = BaseInputConnection.getComposingSpanStart(this);
            int composingEnd = BaseInputConnection.getComposingSpanEnd(this);
            boolean hasPreedit = composingStart != composingEnd;
            if (cursorPosition == mCursorPosition && anchorPosition == mAnchorPosition
                    && hasPreedit == mHasPreedit) {
                return;
            }
            // finishComposingText() drops the composing span without a replace(), so the preedit
            // that Slint still shows is only cleared by a full update.
            if (mHasPreedit || hasPreedit) {
                update();
            } else {
                mCursorPosition = cursorPosition;
                mAnchorPosition = anchorPosition;
                SlintAndroidJavaHelper.updateSelection(cursorPosition, anchorPosition);
            }
            getContext().getSystemService(InputMethodManager.class).updateSelection(SlintInputView.this,
                    cursorPosition, anchorPosition, composingStart, composingEnd);
        }
    }

    public SlintInputView(Context context) {
        super(context);
        setFocusable(true);
        setFocusableInTouchMode(true);
        mEditable = new SlintEditable();
    }

    @Override
    public boolean onCheckIsTextEditor() {
        return true;
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo outAttrs) {
        outAttrs.inputType = mInputType;
        outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI;
        outAttrs.initialSelStart = mCursorPosition;
        outAttrs.initialSelEnd = mAnchorPosition;
        // Claudex: a keyboard offers the pictures copied last only to a field that takes them.
        if ((mInputType & EditorInfo.TYPE_MASK_VARIATION) != EditorInfo.TYPE_TEXT_VARIATION_PASSWORD) {
            outAttrs.contentMimeTypes = new String[] { "image/*", "video/*" };
        }
        return new BaseInputConnection(this, true) {
            @Override
            public Editable getEditable() {
                return mEditable;
            }

            // Claudex: content from the keyboard.
            @Override
            public boolean commitContent(android.view.inputmethod.InputContentInfo content, int flags,
                    android.os.Bundle options) {
                try {
                    if ((flags & InputConnection.INPUT_CONTENT_GRANT_READ_URI_PERMISSION) != 0) {
                        content.requestPermission();
                    }
                } catch (RuntimeException refused) {
                    return false;
                }
                PastedFiles.take(getContext(), java.util.Collections.singletonList(content.getContentUri()),
                        content::releasePermission);
                return true;
            }

            @Override
            public boolean beginBatchEdit() {
                mInBatch += 1;
                return super.beginBatchEdit();
            }

            @Override
            public boolean endBatchEdit() {
                mInBatch -= 1;
                if (mInBatch == 0) {
                    if (mPending) {
                        mEditable.update();
                    } else {
                        mEditable.updateSelection();
                    }
                }
                return super.endBatchEdit();
            }

            @Override
            public boolean setSelection(int start, int end) {
                boolean result = super.setSelection(start, end);
                if (mInBatch == 0) {
                    mEditable.updateSelection();
                }
                return result;
            }
        };
    }

    public void setText(String text, int cursorPosition, int anchorPosition, int preeditStart, int preeditEnd,
            int inputType) {
        boolean typeChanged = mInputType != inputType;
        boolean textChanged = !mText.equals(text);
        boolean selectionChanged = mCursorPosition != cursorPosition || mAnchorPosition != anchorPosition;

        mText = text;
        mCursorPosition = cursorPosition;
        mAnchorPosition = anchorPosition;
        mHasPreedit = preeditStart != preeditEnd;
        mInputType = inputType;

        if (typeChanged) {
            mEditable = new SlintEditable();
            Selection.setSelection(mEditable, cursorPosition, anchorPosition);
            getContext().getSystemService(InputMethodManager.class).restartInput(this);
        } else if (textChanged || selectionChanged) {
            mInBatch += 1;
            try {
                if (textChanged) {
                    mEditable.replace(0, mEditable.length(), text);
                }
                if (Selection.getSelectionStart(mEditable) != cursorPosition
                        || Selection.getSelectionEnd(mEditable) != anchorPosition) {
                    Selection.setSelection(mEditable, cursorPosition, anchorPosition);
                }
            } finally {
                mInBatch -= 1;
                mPending = false;
            }
            getContext().getSystemService(InputMethodManager.class)
                    .updateSelection(this, cursorPosition, anchorPosition, preeditStart, preeditEnd);
        }
    }

    @Override
    protected void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        SlintAndroidJavaHelper.setNightMode(newConfig.uiMode & Configuration.UI_MODE_NIGHT_MASK);
        SlintAndroidJavaHelper.setFontScale(newConfig.fontScale);
    }

    private InputHandle updateHandle(InputHandle handle, int id, int x, int y) {
        if (x == -1) {
            hideHandle(handle);
            return handle;
        }
        if (handle == null) {
            handle = new InputHandle(this, id);
            if (mHandleColor != null) {
                handle.setHandleColor(mHandleColor);
            }
        }
        handle.setPosition(x, y);
        return handle;
    }

    private static void hideHandle(InputHandle handle) {
        if (handle != null) {
            handle.hide();
        }
    }

    public void hideCursor() {
        setCursorPos(0, 0, 0, 0, 0, 0);
    }

    // numHandles: 0=hidden, 1=cursor handle, 2=selection handles
    public void setCursorPos(int leftX, int leftY, int rightX, int rightY, int cursorHeight, int numHandles) {
        if (mReading) {
            // Claudex: a keyboard on its way out must not take the handles of the text along.
            if (numHandles == 0) {
                return;
            }
            mReading = false;
        }
        int handleHeight = 0;
        if (numHandles == 1) {
            hideHandle(mLeftHandle);
            hideHandle(mRightHandle);
            mCursorHandle = updateHandle(mCursorHandle, InputHandle.CURSOR, leftX, leftY);
            if (leftX != -1) {
                handleHeight = mCursorHandle.getHeight();
            }
        } else if (numHandles == 2) {
            hideHandle(mCursorHandle);
            mLeftHandle = updateHandle(mLeftHandle, InputHandle.SELECTION_START, leftX, leftY);
            if (leftX != -1) {
                handleHeight = mLeftHandle.getHeight();
            }
            mRightHandle = updateHandle(mRightHandle, InputHandle.SELECTION_END, rightX, rightY);
            if (rightX != -1) {
                handleHeight = mRightHandle.getHeight();
            }
            if (!mActionMenuDeferred) {
                showActionMenu();
            }
        } else {
            if (mCursorHandle != null) {
                handleHeight = mCursorHandle.getHeight();
            }
            hideHandle(mCursorHandle);
            hideHandle(mLeftHandle);
            hideHandle(mRightHandle);
            finishActionMenu();
        }

        mSelectionRect.set(Math.min(leftX, rightX), Math.min(leftY, rightY) - cursorHeight,
                Math.max(leftX, rightX), Math.max(leftY, rightY) + handleHeight);
        if (mCurrentActionMode != null) {
            mCurrentActionMode.invalidateContentRect();
        }
    }

    // Claudex: a selection in text that cannot be edited. An x of -1 is out of view.
    public void setReadingHandles(int leftX, int leftY, int rightX, int rightY, boolean shown) {
        if (shown) {
            mReading = true;
            hideHandle(mCursorHandle);
            mLeftHandle = updateHandle(mLeftHandle, InputHandle.SELECTION_START, leftX, leftY);
            mRightHandle = updateHandle(mRightHandle, InputHandle.SELECTION_END, rightX, rightY);
        } else if (mReading) {
            mReading = false;
            hideCursor();
        }
    }

    public void setHandleColor(int color) {
        mHandleColor = color;
        for (InputHandle handle : new InputHandle[] { mCursorHandle, mLeftHandle, mRightHandle }) {
            if (handle != null) {
                handle.setHandleColor(color);
            }
        }
    }

    public void showActionMenu() {
        if (mCurrentActionMode != null) {
            mCurrentActionMode.invalidate();
            mCurrentActionMode.hide(0);
            return;
        }
        ActionMode.Callback2 action = new ActionMode.Callback2() {
            @Override
            public boolean onCreateActionMode(ActionMode mode, Menu menu) {
                mode.setTitle(null);
                mode.setSubtitle(null);
                mode.setTitleOptionalHint(true);
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                    menu.setGroupDividerEnabled(true);
                }

                final TypedArray a = getContext().obtainStyledAttributes(new int[] {
                        android.R.attr.actionModeCutDrawable,
                        android.R.attr.actionModeCopyDrawable,
                        android.R.attr.actionModePasteDrawable,
                        android.R.attr.actionModeSelectAllDrawable,
                });

                menu.add(Menu.FIRST, MENU_CUT, 0, android.R.string.cut)
                        .setAlphabeticShortcut('x')
                        .setIcon(a.getDrawable(0));
                menu.add(Menu.FIRST, MENU_COPY, 1, android.R.string.copy)
                        .setAlphabeticShortcut('c')
                        .setIcon(a.getDrawable(1));
                menu.add(Menu.FIRST, MENU_PASTE, 2, android.R.string.paste)
                        .setAlphabeticShortcut('v')
                        .setIcon(a.getDrawable(2));
                menu.add(Menu.FIRST, MENU_SELECT_ALL, 3, android.R.string.selectAll)
                        .setAlphabeticShortcut('a')
                        .setIcon(a.getDrawable(3));

                a.recycle();

                return true;
            }

            @Override
            public boolean onPrepareActionMode(ActionMode mode, Menu menu) {
                int selectionStart = Selection.getSelectionStart(mEditable);
                int selectionEnd = Selection.getSelectionEnd(mEditable);
                int start = Math.min(selectionStart, selectionEnd);
                int end = Math.max(selectionStart, selectionEnd);
                boolean hasSelection = start >= 0 && start != end;
                boolean editable = (mInputType & EditorInfo.TYPE_MASK_CLASS) != EditorInfo.TYPE_NULL;
                boolean password = (mInputType & EditorInfo.TYPE_MASK_VARIATION)
                        == EditorInfo.TYPE_TEXT_VARIATION_PASSWORD;
                ClipboardManager clipboard = getContext().getSystemService(ClipboardManager.class);
                menu.findItem(MENU_CUT).setVisible(hasSelection && editable && !password);
                menu.findItem(MENU_COPY).setVisible(hasSelection && !password);
                menu.findItem(MENU_PASTE).setVisible(editable && clipboard.hasPrimaryClip());
                menu.findItem(MENU_SELECT_ALL).setVisible(start > 0 || end < mEditable.length());
                return true;
            }

            @Override
            public boolean onActionItemClicked(ActionMode mode, MenuItem item) {
                SlintAndroidJavaHelper.popupMenuAction(item.getItemId());
                mode.finish();
                return true;
            }

            @Override
            public void onDestroyActionMode(ActionMode action) {
                mCurrentActionMode = null;
            }

            // Introduced in API level 23
            @Override
            public void onGetContentRect(ActionMode mode, View view, Rect outRect) {
                // The selection rect is in window coordinates, Android expects it relative to the
                // view, which sits below the status bar unless the window is edge-to-edge.
                int[] location = new int[2];
                view.getLocationInWindow(location);
                outRect.set(mSelectionRect);
                outRect.offset(-location[0], -location[1]);
            }
        };
        mCurrentActionMode = startActionMode(action, ActionMode.TYPE_FLOATING);
    }

    void deferActionMenu(boolean deferred) {
        mActionMenuDeferred = deferred;
        if (deferred) {
            finishActionMenu();
        }
    }

    void finishActionMenu() {
        if (mCurrentActionMode != null) {
            mCurrentActionMode.finish();
            mCurrentActionMode = null;
        }
    }
}

public class SlintAndroidJavaHelper {
    private final Activity mActivity;
    private final SlintInputView mInputView;

    public SlintAndroidJavaHelper(Activity activity) {
        mActivity = activity;
        mInputView = new SlintInputView(activity);
        mActivity.runOnUiThread(this::attachInputView);
    }

    private void attachInputView() {
        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT);
        mActivity.addContentView(mInputView, params);
        View rootView = rootView();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            rootView.setOnApplyWindowInsetsListener((v, insets) -> dispatchInsets(insets));
            // Attach the IME animation callback to the input view rather than the
            // decor root: some OEM ROMs fail to render the IME surface when an
            // animation callback is installed on the window's root view.
            mInputView.setWindowInsetsAnimationCallback(
                    new WindowInsetsAnimation.Callback(
                            WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
                        @Override
                        public WindowInsets onProgress(WindowInsets insets,
                                List<WindowInsetsAnimation> runningAnimations) {
                            return dispatchInsets(insets);
                        }
                    });
        } else {
            rootView.getViewTreeObserver().addOnGlobalLayoutListener(this::dispatchLayoutInsets);
        }
        // On API 34+, Back arrives via OnBackInvokedDispatcher; forward
        // it into Slint's key-event pipeline.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            mActivity.getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    OnBackInvokedDispatcher.PRIORITY_DEFAULT, SlintAndroidJavaHelper::onBackInvoked);
        }
    }

    private View rootView() {
        return mActivity.getWindow().getDecorView().getRootView();
    }

    private static void sendInsets(Rect window, Rect safeArea, Rect keyboard) {
        setInsets(
                window.top, window.left, window.bottom, window.right,
                safeArea.top, safeArea.left, safeArea.bottom, safeArea.right,
                keyboard.top, keyboard.left, keyboard.bottom, keyboard.right);
    }

    // Claudex: where this window is. One given a size of its own, as a panel
    // is, covers less than the bounds of its activity.
    private Rect ownBounds(WindowMetrics metrics) {
        View root = rootView();
        if (root.getHeight() == 0 || mActivity.getWindow().getAttributes().height <= 0) {
            return metrics.getBounds();
        }
        int[] where = new int[2];
        root.getLocationOnScreen(where);
        return new Rect(where[0], where[1], where[0] + root.getWidth(), where[1] + root.getHeight());
    }

    // Claudex: only what lies over this window.
    private Rect safeArea(WindowMetrics metrics) {
        WindowInsets insets = metrics.getWindowInsets();
        Insets safeArea = Insets.max(
                insets.getInsets(WindowInsets.Type.systemBars()),
                insets.getInsets(WindowInsets.Type.displayCutout()));
        Rect bounds = metrics.getBounds();
        Rect own = ownBounds(metrics);
        return new Rect(
                Math.max(0, safeArea.left - (own.left - bounds.left)),
                Math.max(0, safeArea.top - (own.top - bounds.top)),
                Math.max(0, safeArea.right - (bounds.right - own.right)),
                Math.max(0, safeArea.bottom - (bounds.bottom - own.bottom)));
    }

    private WindowInsets dispatchInsets(WindowInsets insets) {
        // The listener-supplied `insets` reflects what reaches the decor view
        // AFTER any ancestor has consumed insets, so in edge-to-edge mode the
        // system bars and the display cutout often arrive as zero. Read those
        // from the WindowManager instead, which always returns the unconsumed
        // values. The IME inset still comes from the listener stream so
        // keyboard show/hide animates.
        WindowMetrics metrics = mActivity.getWindowManager().getCurrentWindowMetrics();
        Insets keyboard = insets.getInsets(WindowInsets.Type.ime());
        sendInsets(ownBounds(metrics), safeArea(metrics),
                new Rect(keyboard.left, keyboard.top, keyboard.right, keyboard.bottom));
        return insets;
    }

    private void dispatchLayoutInsets() {
        Rect windowRect = get_view_rect();
        Rect safeArea = get_safe_area();

        // This is only an approximation, because SDK level < 30 doesn't provide
        // a way to get the keyboard area directly.
        Rect visibleRect = new Rect();
        rootView().getWindowVisibleDisplayFrame(visibleRect);
        int top = windowRect.top - visibleRect.top;
        int left = windowRect.left - visibleRect.left;
        int bottom = windowRect.bottom - visibleRect.bottom;
        int right = windowRect.right - visibleRect.right;

        // only take the largest value (it's probably always going to be bottom)
        Rect keyboard = new Rect();
        if (bottom >= Math.max(left, Math.max(top, right))) {
            keyboard.bottom = bottom;
        } else if (left >= Math.max(top, right)) {
            keyboard.left = left;
        } else if (top >= right) {
            keyboard.top = top;
        } else {
            keyboard.right = right;
        }

        sendInsets(windowRect, safeArea, keyboard);
    }

    public void show_keyboard() {
        mActivity.runOnUiThread(() -> {
            mInputView.requestFocus();
            mActivity.getSystemService(InputMethodManager.class).showSoftInput(mInputView, 0);
        });
    }

    public void hide_keyboard() {
        mActivity.runOnUiThread(() -> {
            mActivity.getSystemService(InputMethodManager.class)
                    .hideSoftInputFromWindow(mInputView.getWindowToken(), 0);
            mInputView.clearFocus();
            mInputView.hideCursor();
        });
    }

    // Called from Rust when an OnBackInvokedCallback fires and Slint's key
    // dispatch reports the Back key as unhandled — preserves the legacy
    // Back-closes-the-activity default.
    public void finish_activity() {
        mActivity.runOnUiThread(mActivity::finish);
    }

    public static native void updateText(String text, int cursorPosition, int anchorPosition, int preeditStart,
            int preeditEnd);

    public static native void updateSelection(int cursorPosition, int anchorPosition);

    public static native void setNightMode(int nightMode);

    public static native void setFontScale(float fontScale);

    public static native void onBackInvoked();

    public static native void moveCursorHandle(int id, int posX, int posY);

    public static native void popupMenuAction(int id);

    // Claudex: a file that was pasted, copied into the app; an empty path when it could not be read.
    public static native void pasted(String path);

    public static native void setInsets(int windowTop, int windowLeft, int windowBottom, int windowRight,
            int safeAreaTop, int safeAreaLeft, int safeAreaBottom, int safeAreaRight,
            int keyboardTop, int keyboardLeft, int keyboardBottom, int keyboardRight);

    public void set_imm_data(String text, int cursorPosition, int anchorPosition, int preeditStart, int preeditEnd,
            int curX, int curY, int anchorX, int anchorY, int cursorHeight, int inputType,
            boolean showCursorHandles) {
        mActivity.runOnUiThread(() -> {
            int selStart = Math.min(cursorPosition, anchorPosition);
            int selEnd = Math.max(cursorPosition, anchorPosition);
            mInputView.setText(text, selStart, selEnd, preeditStart, preeditEnd, inputType);
            int numHandles = 0;
            // Claudex: nothing to place the cursor in, no handle; as Android's own fields do.
            if (showCursorHandles && !text.isEmpty()) {
                numHandles = cursorPosition == anchorPosition ? 1 : 2;
            }
            if (cursorPosition < anchorPosition) {
                mInputView.setCursorPos(curX, curY, anchorX, anchorY, cursorHeight, numHandles);
            } else {
                mInputView.setCursorPos(anchorX, anchorY, curX, curY, cursorHeight, numHandles);
            }
        });
    }

    public void set_reading_handles(int leftX, int leftY, int rightX, int rightY, boolean shown) {
        mActivity.runOnUiThread(() -> mInputView.setReadingHandles(leftX, leftY, rightX, rightY, shown));
    }

    public void set_handle_color(int color) {
        mActivity.runOnUiThread(() -> mInputView.setHandleColor(color));
    }

    // Uses dark system bar icons when `light` is true, light ones otherwise.
    public void set_light_system_bars(boolean light) {
        mActivity.runOnUiThread(() -> {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                int mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                        | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                mActivity.getWindow().getInsetsController().setSystemBarsAppearance(light ? mask : 0, mask);
                return;
            }
            int flags = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                flags |= View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
            }
            View decorView = mActivity.getWindow().getDecorView();
            int visibility = decorView.getSystemUiVisibility();
            decorView.setSystemUiVisibility(light ? visibility | flags : visibility & ~flags);
        });
    }

    public int color_scheme() {
        return mActivity.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
    }

    public float font_scale() {
        return mActivity.getResources().getConfiguration().fontScale;
    }

    public float horizontal_scroll_factor() {
        return ViewConfiguration.get(mActivity).getScaledHorizontalScrollFactor();
    }

    public float vertical_scroll_factor() {
        return ViewConfiguration.get(mActivity).getScaledVerticalScrollFactor();
    }

    public boolean animators_enabled() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            return ValueAnimator.areAnimatorsEnabled();
        }
        return Settings.Global.getFloat(mActivity.getContentResolver(), Settings.Global.ANIMATOR_DURATION_SCALE, 1.0f) != 0;
    }

    public int accent_color() {
        TypedArray a = mActivity.getTheme().obtainStyledAttributes(new int[] { android.R.attr.colorAccent });
        int color = a.getColor(0, 0);
        a.recycle();
        return color;
    }

    // Get the size of the window
    public Rect get_view_rect() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            // On Android 11 and above, we can get the window bounds directly
            return ownBounds(mActivity.getWindowManager().getCurrentWindowMetrics());
        }
        View rootView = rootView();
        return new Rect(rootView.getLeft(), rootView.getTop(), rootView.getRight(), rootView.getBottom());
    }

    // On SDK level < 30, returns the inset for the safe area and the keyboard.
    // On SDK level >= 30, returns the inset for the safe area only.
    public Rect get_safe_area() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return safeArea(mActivity.getWindowManager().getCurrentWindowMetrics());
        }
        // Note: `View.getRootWindowInsets` requires API level 23 or above
        WindowInsets insets = rootView().getRootWindowInsets();
        if (insets == null) {
            return new Rect();
        }
        return new Rect(
                insets.getStableInsetLeft(),
                insets.getStableInsetTop(),
                insets.getStableInsetRight(),
                insets.getStableInsetBottom());
    }

    public void show_action_menu() {
        mActivity.runOnUiThread(mInputView::showActionMenu);
    }

    public void defer_action_menu(boolean deferred) {
        mActivity.runOnUiThread(() -> mInputView.deferActionMenu(deferred));
    }

    public void hide_action_menu() {
        mActivity.runOnUiThread(mInputView::finishActionMenu);
    }

    public String get_clipboard() {
        FutureTask<String> future = new FutureTask<>(() -> {
            ClipData clip = mActivity.getSystemService(ClipboardManager.class).getPrimaryClip();
            if (clip == null || clip.getItemCount() == 0) {
                return null;
            }
            // Claudex: files are pasted as files, not as the address of one.
            java.util.List<android.net.Uri> files = PastedFiles.of(mActivity, clip);
            if (!files.isEmpty()) {
                PastedFiles.take(mActivity, files, null);
                return null;
            }
            CharSequence text = clip.getItemAt(0).coerceToText(mActivity);
            return text == null ? null : text.toString();
        });

        mActivity.runOnUiThread(future);
        try {
            return future.get();
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return null;
        } catch (ExecutionException e) {
            Log.w("slint", "Failed to read the clipboard", e.getCause());
            return null;
        }
    }

    public void set_clipboard(String text) {
        mActivity.runOnUiThread(() -> mActivity.getSystemService(ClipboardManager.class)
                .setPrimaryClip(ClipData.newPlainText(null, text)));
    }
}
