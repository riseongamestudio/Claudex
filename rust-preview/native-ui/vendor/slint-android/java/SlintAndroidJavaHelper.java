// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

// cSpell:ignore drawables javahelper Spannable tbstart tbend

package dev.slint.android;

import android.animation.ValueAnimator;
import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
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
import android.view.WindowManager;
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
    // Claudex: where the finger went down, and whether it has left that place.
    private float mDownX;
    private float mDownY;
    private boolean mDragged;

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
                mDownX = ev.getRawX();
                mDownY = ev.getRawY();
                mDragged = false;
                break;
            case MotionEvent.ACTION_UP:
                // Claudex: a tap on the handle of the cursor brings up what can be done
                // there, such as pasting, and another one puts it away.
                if (!mDragged && mId == CURSOR) {
                    mRootView.toggleActionMenu();
                }
                mRootView.dragHandle(false);
                break;
            case MotionEvent.ACTION_CANCEL:
                mRootView.dragHandle(false);
                break;
            case MotionEvent.ACTION_MOVE:
                if (!mDragged) {
                    int slop = android.view.ViewConfiguration.get(getContext()).getScaledTouchSlop();
                    if (Math.hypot(ev.getRawX() - mDownX, ev.getRawY() - mDownY) < slop) {
                        break;
                    }
                    mDragged = true;
                }
                mRootView.dragHandle(true);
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
    private static final java.util.concurrent.atomic.AtomicLong NEXT = new java.util.concurrent.atomic.AtomicLong();
    private static final java.util.Set<String> COPYING = new java.util.HashSet<>();

    static java.util.List<android.net.Uri> of(Context context, ClipData clip) {
        java.util.List<android.net.Uri> files = new java.util.ArrayList<>();
        for (int at = 0; at < clip.getItemCount() && files.size() < 6; at++) {
            android.net.Uri uri = clip.getItemAt(at).getUri();
            if (uri != null && "content".equals(uri.getScheme()) && !files.contains(uri)) {
                files.add(uri);
            }
        }
        return files;
    }

    static void take(Context context, java.util.List<android.net.Uri> files, Runnable after) {
        android.content.ContentResolver resolver = context.getApplicationContext().getContentResolver();
        java.io.File root = new java.io.File(context.getFilesDir(), "native-picker");
        java.util.List<android.net.Uri> accepted = new java.util.ArrayList<>();
        synchronized (COPYING) {
            for (android.net.Uri uri : files) {
                if (uri != null && "content".equals(uri.getScheme()) && accepted.size() < 6
                        && COPYING.add(root.getAbsolutePath() + "\n" + uri)) {
                    accepted.add(uri);
                }
            }
        }
        if (accepted.isEmpty()) {
            release(after);
            return;
        }
        final long operation = NEXT.incrementAndGet();
        // Queue this before starting IO: Rust binds the result to this composer, even if focus moves.
        SlintAndroidJavaHelper.pasted(operation, 0, "");
        try {
            new Thread(() -> {
                try {
                    for (android.net.Uri uri : accepted) {
                        String path = "";
                        for (int attempt = 0; attempt < 2; attempt++) {
                            try {
                                path = copy(resolver, uri, root);
                                break;
                            } catch (java.io.IOException | SecurityException unread) {
                                // A keyboard/provider can finish publishing the URI just after commitContent.
                                // Retain its grant while retrying, and never redeliver a successful copy.
                                if (attempt == 0) {
                                    try { Thread.sleep(80); }
                                    catch (InterruptedException interrupted) { Thread.currentThread().interrupt(); break; }
                                }
                            } catch (RuntimeException unread) {
                                break;
                            }
                        }
                        SlintAndroidJavaHelper.pasted(operation, 1, path);
                    }
                } finally {
                    synchronized (COPYING) {
                        for (android.net.Uri uri : accepted) COPYING.remove(root.getAbsolutePath() + "\n" + uri);
                    }
                    release(after);
                    SlintAndroidJavaHelper.pasted(operation, 2, "");
                }
            }, "claudex-paste").start();
        } catch (RuntimeException refused) {
            synchronized (COPYING) {
                for (android.net.Uri uri : accepted) COPYING.remove(root.getAbsolutePath() + "\n" + uri);
            }
            release(after);
            SlintAndroidJavaHelper.pasted(operation, 1, "");
            SlintAndroidJavaHelper.pasted(operation, 2, "");
        }
    }

    private static void release(Runnable after) {
        if (after != null) {
            try { after.run(); } catch (RuntimeException ignored) { /* The grant may already be gone. */ }
        }
    }

    static void failed() {
        long operation = NEXT.incrementAndGet();
        SlintAndroidJavaHelper.pasted(operation, 0, "");
        SlintAndroidJavaHelper.pasted(operation, 1, "");
        SlintAndroidJavaHelper.pasted(operation, 2, "");
    }

    private static String copy(android.content.ContentResolver resolver, android.net.Uri uri, java.io.File root)
            throws java.io.IOException {
        java.io.File folder = new java.io.File(root, java.util.UUID.randomUUID().toString());
        if (!folder.mkdirs()) {
            throw new java.io.IOException("no private folder");
        }
        java.io.File file = new java.io.File(folder, name(resolver, uri));
        boolean whole = false;
        try {
            try (java.io.InputStream in = resolver.openInputStream(uri);
                    java.io.OutputStream out = new java.io.FileOutputStream(file)) {
                if (in == null) {
                    throw new java.io.IOException("no content");
                }
                byte[] part = new byte[64 * 1024];
                long total = 0;
                for (int count; (count = in.read(part)) >= 0;) {
                    if (count > MOST - total) {
                        throw new java.io.IOException("too large");
                    }
                    out.write(part, 0, count);
                    total += count;
                }
                if (total == 0) {
                    throw new java.io.IOException("empty");
                }
            }
            // Providers are not required to offer DISPLAY_NAME or MIME metadata. Still attach an
            // image as an image, using only a small header from our already-owned copy.
            if (file.getName().indexOf('.') < 0) {
                String ending = imageEnding(file);
                if (ending != null) {
                    java.io.File named = new java.io.File(folder, file.getName() + "." + ending);
                    if (!file.renameTo(named)) throw new java.io.IOException("cannot name image");
                    file = named;
                }
            }
            whole = true; // Includes successful stream close; never deliver a partial file.
            return file.getAbsolutePath();
        } finally {
            if (!whole) {
                file.delete();
                folder.delete();
            }
        }
    }

    private static String imageEnding(java.io.File file) throws java.io.IOException {
        byte[] header = new byte[12];
        int count = 0;
        try (java.io.InputStream in = new java.io.FileInputStream(file)) {
            while (count < header.length) {
                int read = in.read(header, count, header.length - count);
                if (read < 0) break;
                count += read;
            }
        }
        if (count >= 8 && header[0] == (byte) 137 && header[1] == 'P' && header[2] == 'N'
                && header[3] == 'G' && header[4] == 13 && header[5] == 10 && header[6] == 26 && header[7] == 10) return "png";
        if (count >= 3 && header[0] == (byte) 255 && header[1] == (byte) 216 && header[2] == (byte) 255) return "jpg";
        if (count >= 6 && header[0] == 'G' && header[1] == 'I' && header[2] == 'F'
                && header[3] == '8' && (header[4] == '7' || header[4] == '9') && header[5] == 'a') return "gif";
        if (count >= 12 && header[0] == 'R' && header[1] == 'I' && header[2] == 'F' && header[3] == 'F'
                && header[8] == 'W' && header[9] == 'E' && header[10] == 'B' && header[11] == 'P') return "webp";
        return null;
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
        String type = null;
        try { type = resolver.getType(uri); } catch (RuntimeException unavailable) { /* Metadata is optional. */ }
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
    private PopupWindow mBubbleMenu;
    private android.widget.Toolbar mBubbleToolbar;
    private boolean mActionMenuDeferred = false;
    // Claudex: the handles belong to a selection in text that cannot be edited.
    private boolean mReading = false;

    // The ids that callback_popup_menu_action in javahelper.rs expects.
    private static final int MENU_CUT = 0;
    private static final int MENU_COPY = 1;
    private static final int MENU_PASTE = 2;
    private static final int MENU_SELECT_ALL = 3;
    private static final int MENU_REPLY = 4;
    private static final int MENU_SHARE = 5;
    // Claudex: what other apps do with selected words, such as translating them.
    private static final int MENU_OTHERS = 100;

    // Claudex: the words selected in text that cannot be edited, and the app's own entry.
    private String mReadingText;
    private String mReadingReply = "";
    private boolean mHandleDragged = false;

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
                if (content == null || content.getContentUri() == null
                        || content.getDescription() == null
                        || !(content.getDescription().hasMimeType("image/*")
                            || content.getDescription().hasMimeType("video/*"))) {
                    return super.commitContent(content, flags, options);
                }
                try {
                    if ((flags & InputConnection.INPUT_CONTENT_GRANT_READ_URI_PERMISSION) != 0) {
                        content.requestPermission();
                    }
                } catch (RuntimeException refused) {
                    PastedFiles.failed();
                    return true; // Already handled: do not make the IME fall back and paste it twice.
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

    // Claudex: the menu of a selection in text that cannot be edited, around its place.
    public void setReadingMenu(int left, int top, int right, int bottom, String text, String reply, boolean shown) {
        if (!shown) {
            if (mReadingText != null) {
                mReadingText = null;
                finishActionMenu();
            }
            return;
        }
        mReadingText = text;
        mReadingReply = reply;
        int foot = mLeftHandle == null ? 0 : mLeftHandle.getDrawable().getIntrinsicHeight();
        mSelectionRect.set(left, top, right, bottom + foot);
        if (mHandleDragged) {
            return;
        }
        if (mCurrentActionMode == null) {
            showActionMenu();
        } else {
            mCurrentActionMode.invalidateContentRect();
        }
    }

    // Claudex: the menu stays away while a handle is being dragged.
    void dragHandle(boolean dragged) {
        boolean ended = mHandleDragged && !dragged;
        mHandleDragged = dragged;
        if (ended && mReadingText != null) {
            showActionMenu();
        }
    }

    private String selectedText() {
        if (mReadingText != null) {
            return mReadingText;
        }
        int start = Selection.getSelectionStart(mEditable);
        int end = Selection.getSelectionEnd(mEditable);
        return start < 0 || end < 0 ? "" : mEditable.subSequence(Math.min(start, end), Math.max(start, end)).toString();
    }

    private void addOtherApps(Menu menu) {
        PackageManager packages = getContext().getPackageManager();
        Intent ask = new Intent(Intent.ACTION_PROCESS_TEXT).setType("text/plain");
        int n = 0;
        for (ResolveInfo app : packages.queryIntentActivities(ask, 0)) {
            boolean allowed = app.activityInfo.exported && (app.activityInfo.permission == null
                    || getContext().checkSelfPermission(app.activityInfo.permission) == PackageManager.PERMISSION_GRANTED);
            if (!allowed || app.activityInfo.packageName.equals(getContext().getPackageName())) {
                continue;
            }
            Intent open = new Intent(ask)
                    .setClassName(app.activityInfo.packageName, app.activityInfo.name)
                    .putExtra(Intent.EXTRA_PROCESS_TEXT_READONLY, true);
            menu.add(Menu.FIRST, MENU_OTHERS + n, MENU_OTHERS + n, app.loadLabel(packages))
                    .setIntent(open)
                    .setShowAsAction(MenuItem.SHOW_AS_ACTION_IF_ROOM);
            n++;
        }
    }

    // Whether the entry was for another app, and is dealt with.
    private boolean toOtherApp(MenuItem item) {
        String text = selectedText();
        Intent open = item.getIntent();
        if (item.getItemId() == MENU_SHARE) {
            open = Intent.createChooser(
                    new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), null);
        } else if (open != null) {
            open.putExtra(Intent.EXTRA_PROCESS_TEXT, text);
        } else {
            return false;
        }
        try {
            getContext().startActivity(open);
        } catch (RuntimeException e) {
            Log.w("Claudex", "The other app did not open", e);
        }
        return true;
    }

    public void setHandleColor(int color) {
        mHandleColor = color;
        for (InputHandle handle : new InputHandle[] { mCursorHandle, mLeftHandle, mRightHandle }) {
            if (handle != null) {
                handle.setHandleColor(color);
            }
        }
    }

    // Embedded tasks can get the entire transparent overflow area of the
    // platform floating menu as a touchable window. In bubbles keep the platform
    // Toolbar exactly one row high. Its overflow opens in a separate window.
    // This is only for read-only messages. EditText owns all its own interaction.
    private void showBubbleMenu() {
        int w = getRootView().getWidth(), h = getRootView().getHeight();
        if (w < 1 || h < 1 || !isAttachedToWindow()) return;
        float scale = getResources().getDisplayMetrics().density;
        int gap = Math.round(6 * scale);
        float fontScale = getResources().getConfiguration().fontScale;
        int width = Math.max(1, Math.min(w - 2 * gap, Math.round(
                (fontScale > 1.05f ? 252 * Math.min(fontScale, 1.38f) : 348) * scale)));
        int height = Math.min(h, Math.round(48 * scale));
        int x = Math.max(gap, Math.min(w - width - gap, mSelectionRect.centerX() - width / 2));
        int y = mSelectionRect.top - height - gap;
        if (y < 0) y = Math.min(h - height, mSelectionRect.bottom + gap);
        if (mBubbleMenu == null) {
            android.widget.Toolbar bar = new android.widget.Toolbar(
                    new android.view.ContextThemeWrapper(getContext(), android.R.style.Theme_Material_NoActionBar));
            bar.setContentInsetsAbsolute(0, 0);
            android.graphics.drawable.GradientDrawable bg = new android.graphics.drawable.GradientDrawable();
            bg.setColor(0xff393735);
            bg.setCornerRadius(10 * scale);
            bar.setBackground(bg);
            Menu menu = bar.getMenu();
            menu.add(Menu.NONE, MENU_REPLY, 0, mReadingReply).setVisible(!mReadingReply.isEmpty())
                    .setShowAsAction(width >= 260 * scale ? MenuItem.SHOW_AS_ACTION_ALWAYS : MenuItem.SHOW_AS_ACTION_IF_ROOM);
            menu.add(Menu.NONE, MENU_COPY, 1, android.R.string.copy).setShowAsAction(MenuItem.SHOW_AS_ACTION_ALWAYS);
            menu.add(Menu.NONE, MENU_SELECT_ALL, 2, android.R.string.selectAll)
                    .setShowAsAction(width >= 340 * scale && getResources().getConfiguration().fontScale <= 1.05f
                            ? MenuItem.SHOW_AS_ACTION_ALWAYS : MenuItem.SHOW_AS_ACTION_IF_ROOM);
            int share = getResources().getIdentifier("share", "string", "android");
            menu.add(Menu.FIRST, MENU_SHARE, 3, share == 0 ? "Chia sẻ" : getContext().getString(share));
            addOtherApps(menu);
            for (int i = 0; i < menu.size(); i++) {
                if (menu.getItem(i).getItemId() >= MENU_OTHERS) menu.getItem(i).setShowAsAction(MenuItem.SHOW_AS_ACTION_NEVER);
            }
            bar.setOnMenuItemClickListener(item -> {
                if (!toOtherApp(item)) SlintAndroidJavaHelper.popupMenuAction(item.getItemId());
                finishActionMenu();
                return true;
            });
            mBubbleToolbar = bar;
            mBubbleMenu = new PopupWindow(bar, width, height, false);
            mBubbleMenu.setElevation(4 * scale);
            mBubbleMenu.showAtLocation(this, Gravity.TOP | Gravity.LEFT, x, y);
        } else {
            mBubbleToolbar.getMenu().findItem(MENU_REPLY).setTitle(mReadingReply).setVisible(!mReadingReply.isEmpty());
            mBubbleMenu.update(x, y, width, height);
        }
    }

    public void showActionMenu() {
        if (mReadingText != null && Build.VERSION.SDK_INT >= 30
                && (android.app.Application.getProcessName().contains(":bubble")
                    || (Build.VERSION.SDK_INT >= 31 && getContext() instanceof Activity
                        && ((Activity) getContext()).isLaunchedFromBubble()))) {
            showBubbleMenu();
            return;
        }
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
                menu.add(Menu.FIRST, MENU_REPLY, 0, "");
                Context context = getContext();
                int share = context.getResources().getIdentifier("share", "string", "android");
                menu.add(Menu.FIRST, MENU_SHARE, 4, share == 0 ? "Chia sẻ" : context.getString(share));
                addOtherApps(menu);

                return true;
            }

            @Override
            public boolean onPrepareActionMode(ActionMode mode, Menu menu) {
                if (mReadingText != null) {
                    menu.findItem(MENU_CUT).setVisible(false);
                    menu.findItem(MENU_COPY).setVisible(true);
                    menu.findItem(MENU_PASTE).setVisible(false);
                    menu.findItem(MENU_SELECT_ALL).setVisible(true);
                    menu.findItem(MENU_REPLY).setTitle(mReadingReply).setVisible(!mReadingReply.isEmpty());
                    return true;
                }
                menu.findItem(MENU_REPLY).setVisible(false);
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
                menu.findItem(MENU_SHARE).setVisible(hasSelection && !password);
                for (int i = 0; i < menu.size(); i++) {
                    if (menu.getItem(i).getItemId() >= MENU_OTHERS) {
                        menu.getItem(i).setVisible(hasSelection && !password);
                    }
                }
                return true;
            }

            @Override
            public boolean onActionItemClicked(ActionMode mode, MenuItem item) {
                if (!toOtherApp(item)) {
                    SlintAndroidJavaHelper.popupMenuAction(item.getItemId());
                }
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

    void toggleActionMenu() {
        if (mCurrentActionMode != null) {
            finishActionMenu();
        } else {
            showActionMenu();
        }
    }

    void finishActionMenu() {
        if (mBubbleMenu != null) {
            mBubbleToolbar.dismissPopupMenus();
            mBubbleMenu.dismiss();
            mBubbleToolbar = null;
            mBubbleMenu = null;
        }
        if (mCurrentActionMode != null) {
            mCurrentActionMode.finish();
            mCurrentActionMode = null;
        }
    }
}

/** Claudex: only native edits advance this clock; a late Slint echo never replaces newer input. */
final class ComposerSync {
    private String session = "";
    private int sequence;
    private int edited;

    boolean select(String value) {
        if (session.equals(value)) return false;
        session = value;
        edited = 0;
        return true;
    }

    String session() { return session; }
    int edit() { edited = ++sequence; return edited; }
    boolean accepts(int ack) { return ack >= edited; }
}

public class SlintAndroidJavaHelper {
    private final Activity mActivity;
    private final SlintInputView mInputView;
    private NativeComposer mComposer;
    private boolean mEditing;
    private WindowManager.LayoutParams mPanel;
    private final ComposerSync mComposerSync = new ComposerSync();
    private boolean mComposerApplying;
    private boolean mComposerImeVisible;
    private boolean mImeAnimating;
    private boolean mReopenAfterHide;
    private int mComposerFocus;
    private int mComposerX, mComposerY, mComposerWidth, mComposerHeight;
    private final int[] mDecorPosition = new int[2];
    private int mSurfaceX, mSurfaceY;

    /** A real Android editor: Android alone owns its caret, composing spans, handles and toolbar. */
    private final class NativeComposer extends android.widget.EditText {
        private boolean touching;
        private ActionMode editingMode;
        private boolean waitingForWindow;

        // A focusable panel gets its input connection after the window-focus
        // callback. Post to the editor itself, and also handle a tap when it
        // already owns focus (Back can dismiss just the keyboard).
        private final Runnable showIme = () -> {
            if (!waitingForWindow || !mEditing || !mKeyboardWanted || !isShown()
                    || !isAttachedToWindow() || !hasWindowFocus()) return;
            if (!hasFocus() && !requestFocus()) return;
            waitingForWindow = false;
            InputMethodManager imm = getContext().getSystemService(InputMethodManager.class);
            if (!imm.showSoftInput(this, 0) && Build.VERSION.SDK_INT >= 30
                    && getWindowInsetsController() != null) {
                getWindowInsetsController().show(WindowInsets.Type.ime());
            }
        };

        void requestKeyboard() {
            if (!composerShown()) return;
            mReopenAfterHide = mImeAnimating && mComposerImeVisible;
            setShowSoftInputOnFocus(true);
            if (!mEditing || !mKeyboardWanted) touched();
            waitingForWindow = true;
            removeCallbacks(showIme);
            post(showIme);
        }

        NativeComposer(Context context) {
            super(context);
            setId(View.generateViewId());
            setBackground(null);
            setPadding(0, 0, 0, 0);
            setIncludeFontPadding(false);
            setTextSize(android.util.TypedValue.COMPLEX_UNIT_DIP, 15);
            setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
            setSingleLine(false);
            setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_FLAG_MULTI_LINE
                    | android.text.InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
            setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_ENTER_ACTION);
            setShowSoftInputOnFocus(false);
            setHorizontallyScrolling(false);
            setVerticalScrollBarEnabled(false);
            setOverScrollMode(View.OVER_SCROLL_IF_CONTENT_SCROLLS);
            setVisibility(View.GONE);
            addTextChangedListener(new android.text.TextWatcher() {
                public void beforeTextChanged(CharSequence text, int start, int count, int after) {}
                public void onTextChanged(CharSequence text, int start, int before, int count) {}
                public void afterTextChanged(Editable text) {
                    if (!mComposerApplying && !mComposerSync.session().isEmpty()) {
                        composerEdited(mComposerSync.session(), text.toString(), mComposerSync.edit());
                    }
                }
            });
        }

        private void touched() {
            if (!mComposerSync.session().isEmpty()) {
                mSlintKeyboardPending = false;
                mKeyboardWanted = true;
                mInputView.removeCallbacks(mPutAway);
                mInputView.hideCursor();
                mInputView.finishActionMenu();
                activateComposer();
                setCursorVisible(true);
                composerTouched();
            }
        }

        @Override
        public boolean onTouchEvent(MotionEvent event) {
            touching = event.getActionMasked() == MotionEvent.ACTION_DOWN;
            if (touching) {
                setShowSoftInputOnFocus(true);
                touched();
            }
            try {
                boolean handled = super.onTouchEvent(event);
                if (handled && event.getActionMasked() == MotionEvent.ACTION_UP
                        && (!mComposerImeVisible || mImeAnimating || !hasWindowFocus()
                        || (Build.VERSION.SDK_INT >= 30 && getRootWindowInsets() != null
                            && !getRootWindowInsets().isVisible(WindowInsets.Type.ime())))) {
                    requestKeyboard();
                }
                return handled;
            }
            finally { touching = false; }
        }

        @Override
        protected void onFocusChanged(boolean focused, int direction, Rect previous) {
            super.onFocusChanged(focused, direction, previous);
            if (focused && !touching && !mComposerApplying) touched();
        }

        @Override
        public ActionMode startActionMode(ActionMode.Callback callback, int type) {
            // A bare application panel ends at ViewRootImpl, whose
            // startActionModeForChild returns null. DecorView provides the
            // platform floating toolbar, with this editor as its source.
            editingMode = ((android.view.ViewGroup) mActivity.getWindow().getDecorView())
                    .startActionModeForChild(this, callback, type);
            return editingMode;
        }

        void finishSelection() {
            if (hasSelection()) setSelection(getSelectionEnd());
            if (editingMode != null) {
                editingMode.finish();
                editingMode = null;
            }
        }

        void keyboardClosed() {
            mComposerImeVisible = false;
            waitingForWindow = false;
            mReopenAfterHide = false;
            removeCallbacks(showIme);
            finishSelection();
            setCursorVisible(false);
            setShowSoftInputOnFocus(false);
            clearFocus();
            if (mEditing) {
                mEditing = false;
                placeComposer();
            }
        }

        @Override public void onWindowFocusChanged(boolean focused) {
            super.onWindowFocusChanged(focused);
            if (focused && waitingForWindow) {
                removeCallbacks(showIme);
                post(showIme);
            }
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo attributes) {
            InputConnection original = super.onCreateInputConnection(attributes);
            if (original == null) return null;
            attributes.imeOptions |= EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_ENTER_ACTION;
            attributes.contentMimeTypes = new String[] { "image/*", "video/*" };
            return new android.view.inputmethod.InputConnectionWrapper(original, false) {
                @Override
                public boolean commitContent(android.view.inputmethod.InputContentInfo content, int flags,
                        android.os.Bundle options) {
                    if (content == null || content.getContentUri() == null || content.getDescription() == null
                            || !(content.getDescription().hasMimeType("image/*")
                                || content.getDescription().hasMimeType("video/*"))) {
                        return super.commitContent(content, flags, options);
                    }
                    try {
                        if ((flags & InputConnection.INPUT_CONTENT_GRANT_READ_URI_PERMISSION) != 0) content.requestPermission();
                    } catch (RuntimeException refused) {
                        PastedFiles.failed();
                        return true;
                    }
                    PastedFiles.take(getContext(), java.util.Collections.singletonList(content.getContentUri()),
                            content::releasePermission);
                    return true;
                }
            };
        }

        @Override
        public boolean onTextContextMenuItem(int id) {
            if (id == android.R.id.paste || id == android.R.id.pasteAsPlainText) {
                try {
                    ClipData clip = getContext().getSystemService(ClipboardManager.class).getPrimaryClip();
                    if (clip != null) {
                        java.util.List<android.net.Uri> files = PastedFiles.of(getContext(), clip);
                        if (!files.isEmpty()) {
                            PastedFiles.take(getContext(), files, null);
                            return true;
                        }
                    }
                } catch (RuntimeException unreadable) {
                    PastedFiles.failed();
                    return true;
                }
            }
            return super.onTextContextMenuItem(id);
        }
    }

    public SlintAndroidJavaHelper(Activity activity) {
        mActivity = activity;
        mInputView = new SlintInputView(activity);
        mActivity.runOnUiThread(this::attachInputView);
    }

    private void attachInputView() {
        // TextView/Editor internals belong to the Android UI looper, not the Slint event-loop thread.
        mComposer = new NativeComposer(mActivity);
        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT);
        mActivity.addContentView(mInputView, params);
        // NativeActivity renders into the Activity surface itself and routes
        // its input queue to native code. A regular child of that decor is
        // invisible. Give Android a real, token-bound editor surface.
        mInputView.addOnAttachStateChangeListener(new View.OnAttachStateChangeListener() {
            public void onViewAttachedToWindow(View v) { placeComposer(); }
            public void onViewDetachedFromWindow(View v) {
                mSlintKeyboardPending = false;
                removeComposer();
            }
        });
        mInputView.getViewTreeObserver().addOnWindowFocusChangeListener(focused -> {
            // Returning from our own EditText panel is asynchronous. Wait until the
            // Activity has an input connection again, then recheck the current owner.
            if (focused && mSlintKeyboardPending) mInputView.post(this::showSlintKeyboard);
        });
        mInputView.addOnLayoutChangeListener((view, l, t, r, b, ol, ot, oright, ob) -> {
            locateComposerSurface(get_view_rect());
            placeComposer();
        });
        View rootView = rootView();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            // Android delivers the destination insets before the first animation
            // frame. Publishing that height and then frame zero moves the chat
            // twice and looks like a keyboard dismissal to the editor.
            java.util.Set<WindowInsetsAnimation> imeAnimations = new java.util.HashSet<>();
            rootView.setOnApplyWindowInsetsListener((v, insets) ->
                    imeAnimations.isEmpty() ? dispatchInsets(insets, true) : insets);
            // Attach the IME animation callback to the input view rather than the
            // decor root: some OEM ROMs fail to render the IME surface when an
            // animation callback is installed on the window's root view.
            mInputView.setWindowInsetsAnimationCallback(
                    new WindowInsetsAnimation.Callback(
                            WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
                        @Override public void onPrepare(WindowInsetsAnimation animation) {
                            if ((animation.getTypeMask() & WindowInsets.Type.ime()) != 0) {
                                imeAnimations.add(animation);
                                mImeAnimating = true;
                            }
                        }

                        @Override public void onEnd(WindowInsetsAnimation animation) {
                            if (!imeAnimations.remove(animation) || !imeAnimations.isEmpty()) return;
                            mImeAnimating = false;
                            WindowInsets settled = rootView.getRootWindowInsets();
                            if (settled != null) dispatchInsets(settled, true);
                        }

                        @Override
                        public WindowInsets onProgress(WindowInsets insets,
                                List<WindowInsetsAnimation> runningAnimations) {
                            return dispatchInsets(insets, imeAnimations.isEmpty());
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

    private static Rect safeArea(WindowInsets insets) {
        Insets safeArea = Insets.max(
                insets.getInsets(WindowInsets.Type.systemBars()),
                insets.getInsets(WindowInsets.Type.displayCutout()));
        return new Rect(safeArea.left, safeArea.top, safeArea.right, safeArea.bottom);
    }

    private WindowInsets dispatchInsets(WindowInsets insets, boolean settled) {
        // The listener-supplied `insets` reflects what reaches the decor view
        // AFTER any ancestor has consumed insets, so in edge-to-edge mode the
        // system bars and the display cutout often arrive as zero. Read those
        // from the WindowManager instead, which always returns the unconsumed
        // values. The IME inset still comes from the listener stream so
        // keyboard show/hide animates.
        WindowMetrics metrics = mActivity.getWindowManager().getCurrentWindowMetrics();
        Insets keyboard = insets.getInsets(WindowInsets.Type.ime());
        if (settled) {
            composerKeyboardInsets(insets.isVisible(WindowInsets.Type.ime()));
            // A reverse rotation can change the origin without changing the size.
            if (locateComposerSurface(metrics.getBounds())) placeComposer();
        }
        if (keyboard.bottom > 0 && !mKeyboardWanted) {
            mInputView.removeCallbacks(mPutAway);
            mInputView.postDelayed(mPutAway, 400);
        }
        sendInsets(metrics.getBounds(), safeArea(metrics.getWindowInsets()),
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
        composerKeyboardInsets(keyboard.bottom > 0);
    }

    private void composerKeyboardInsets(boolean visible) {
        // The Activity and chat panel share system insets. The last hide from a
        // Slint field is not a Back press in the newly activated chat editor.
        if (!mEditing) {
            mComposerImeVisible = false;
            return;
        }
        if (mReopenAfterHide && !mImeAnimating) {
            mReopenAfterHide = false;
            if (!visible && mKeyboardWanted && composerShown()) {
                mComposerImeVisible = false;
                mComposer.requestKeyboard();
                return;
            }
        }
        if (mComposerImeVisible && !visible && mComposer.hasFocus()) {
            mKeyboardWanted = false;
            mComposer.keyboardClosed();
        }
        mComposerImeVisible = visible;
    }

    private boolean composerShown() {
        return mComposer != null && mComposer.getVisibility() == View.VISIBLE && !mComposerSync.session().isEmpty();
    }

    private boolean composerFocused() {
        return composerShown() && mComposer.hasFocus();
    }

    private void removeComposer() {
        mEditing = false;
        if (mPanel != null) {
            mActivity.getWindowManager().removeViewImmediate(mComposer);
            mPanel = null;
        }
    }

    private void activateComposer() {
        if (!composerShown() || mEditing) return;
        mEditing = true;
        placeComposer();
    }

    // Slint supplies pixels relative to the Activity surface. The editor is a
    // separate application window placed relative to the task. Android may
    // inset the surface around a cutout, even when the editor fits on screen.
    private boolean locateComposerSurface(Rect task) {
        if (Build.VERSION.SDK_INT < 28) return false;
        View decor = rootView();
        if (!decor.isAttachedToWindow()) return false;
        decor.getLocationOnScreen(mDecorPosition);
        int x = mDecorPosition[0] - task.left;
        int y = mDecorPosition[1] - task.top;
        if (Build.VERSION.SDK_INT >= 30) {
            // Insets may arrive before the decor moves to a new task origin.
            // A full-width or full-height surface cannot have an inset on that axis.
            if (x < 0 || x > task.width() - decor.getWidth()) x = 0;
            if (y < 0 || y > task.height() - decor.getHeight()) y = 0;
        } else if (mActivity.isInMultiWindowMode()) {
            // On Android 9 and 10 get_view_rect() is local to the window.
            x = y = 0;
        }
        if (x == mSurfaceX && y == mSurfaceY) return false;
        mSurfaceX = x;
        mSurfaceY = y;
        return true;
    }

    private void placeComposer() {
        if (!composerShown() || !mInputView.isAttachedToWindow() || mActivity.isFinishing()
                || mActivity.isDestroyed() || mComposerWidth <= 0 || mComposerHeight <= 0) return;
        int flags = WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                | WindowManager.LayoutParams.FLAG_SPLIT_TOUCH;
        if (!mEditing) flags |= WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE;
        int x = mComposerX + mSurfaceX;
        int y = mComposerY + mSurfaceY;
        if (mPanel != null && mPanel.x == x && mPanel.y == y
                && mPanel.width == mComposerWidth && mPanel.height == mComposerHeight
                && mPanel.flags == flags) return;
        WindowManager.LayoutParams next = new WindowManager.LayoutParams(
                mComposerWidth, mComposerHeight, x, y,
                WindowManager.LayoutParams.TYPE_APPLICATION, flags,
                android.graphics.PixelFormat.TRANSLUCENT);
        next.gravity = Gravity.TOP | Gravity.LEFT;
        // Use this Activity's WindowManager, which supplies its application token.
        // Android Editor disables insertion and selection controllers in subwindows.
        // A token from getWindowToken() would instead bind a panel subwindow.
        // Focus can come straight from a Slint answer. With STATE_UNSPECIFIED,
        // Android hides its IME during the switch, and the late hide looks like
        // Back in the newly focused editor. Transfer the current visibility.
        next.softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_UNCHANGED;
        next.setTitle("Claudex composer");
        if (Build.VERSION.SDK_INT >= 30) next.setFitInsetsTypes(0);
        if (mPanel == null) {
            try { mActivity.getWindowManager().addView(mComposer, next); }
            catch (WindowManager.BadTokenException closing) { return; }
        } else mActivity.getWindowManager().updateViewLayout(mComposer, next);
        mPanel = next;
    }

    public void set_composer(String session, String text, String hint, int x, int y, int width, int height,
            int fg, int muted, int ack, int focus) {
        mActivity.runOnUiThread(() -> {
            // Focus loss/restartInput may synchronously finish the old IME composition. It is
            // part of this presentation update, never a new edit belonging to the next session.
            mComposerApplying = true;
            try {
                String target = session == null ? "" : session;
                boolean changed = mComposerSync.select(target);
                if (changed || target.isEmpty() || width <= 0 || height <= 0) {
                    boolean focused = mComposer.hasFocus();
                    mComposer.keyboardClosed();
                    if (focused) {
                        mKeyboardWanted = false;
                        mActivity.getSystemService(InputMethodManager.class)
                                .hideSoftInputFromWindow(mComposer.getWindowToken(), 0);
                    }
                }
                if (target.isEmpty() || width <= 0 || height <= 0) {
                    mComposer.setVisibility(View.GONE);
                    removeComposer();
                    mComposerFocus = focus;
                    return;
                }
                mComposerX = x; mComposerY = y;
                mComposerWidth = width; mComposerHeight = height;
                mComposer.setVisibility(View.VISIBLE);
                mComposer.setTextColor(fg);
                mComposer.setHintTextColor(muted);
                String placeholder = hint == null ? "" : hint;
                if (!android.text.TextUtils.equals(mComposer.getHint(), placeholder)) mComposer.setHint(placeholder);
                Editable editable = mComposer.getText();
                String value = text == null ? "" : text;
                boolean composing = BaseInputConnection.getComposingSpanStart(editable) >= 0;
                if (changed || (mComposerSync.accepts(ack) && (!composing || value.isEmpty())
                        && !editable.toString().equals(value))) {
                    int start = mComposer.getSelectionStart(), end = mComposer.getSelectionEnd();
                    mComposer.setText(value);
                    int size = value.length();
                    mComposer.setSelection(changed ? size : Math.max(0, Math.min(start, size)),
                            changed ? size : Math.max(0, Math.min(end, size)));
                    if (changed) mActivity.getSystemService(InputMethodManager.class).restartInput(mComposer);
                }
                if (mEditing) mInputView.hideCursor();
                placeComposer();
                if (mComposerFocus != focus) {
                    mComposerFocus = focus;
                    if (mActivity.hasWindowFocus() || mComposer.hasWindowFocus()) {
                        mComposer.touched();
                        mComposer.requestKeyboard();
                    }
                }
            } finally { mComposerApplying = false; }
        });
    }

    // Claudex: showing and hiding only ask the system, which may answer them out of
    // order or by itself. A keyboard that types into nothing is put away again.
    private boolean mKeyboardWanted = false;
    private final Runnable mPutAway = () -> {
        WindowInsets now = rootView().getRootWindowInsets();
        if (!composerFocused() && !mKeyboardWanted && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && now != null
                && now.isVisible(WindowInsets.Type.ime())) {
            hide_keyboard();
        }
    };

    private boolean mSlintKeyboardPending;

    private void showSlintKeyboard() {
        if (!mSlintKeyboardPending || mEditing || !mKeyboardWanted
                || !mInputView.isAttachedToWindow() || !mActivity.hasWindowFocus()) return;
        mSlintKeyboardPending = false;
        if (!mInputView.requestFocus()) return;
        InputMethodManager imm = mActivity.getSystemService(InputMethodManager.class);
        if (!imm.showSoftInput(mInputView, 0) && Build.VERSION.SDK_INT >= 30
                && mInputView.getWindowInsetsController() != null) {
            mInputView.getWindowInsetsController().show(WindowInsets.Type.ime());
        }
    }

    public void show_keyboard() {
        mActivity.runOnUiThread(() -> {
            // A visible chat editor can share the screen with an editable question.
            // Only a focused window may initiate a transfer. Never raise a keyboard
            // underneath a different activity or bubble.
            if (!mActivity.hasWindowFocus() && !(mEditing && mComposer.hasWindowFocus())) return;
            mInputView.removeCallbacks(mPutAway);
            mKeyboardWanted = true;
            mSlintKeyboardPending = true;
            if (mEditing) mComposer.keyboardClosed();
            showSlintKeyboard();
        });
    }

    // The composer is a separate Android window. Moving Slint focus alone
    // cannot dismiss an IME served by that window.
    public void open_media_panel() {
        mActivity.runOnUiThread(() -> {
            if (mComposer == null) return;
            mKeyboardWanted = false;
            InputMethodManager imm = mActivity.getSystemService(InputMethodManager.class);
            if (mComposer.isAttachedToWindow()) {
                imm.hideSoftInputFromWindow(mComposer.getWindowToken(), 0);
            }
            mComposer.keyboardClosed();
            hide_keyboard();
        });
    }

    public void hide_keyboard() {
        mActivity.runOnUiThread(() -> {
            mSlintKeyboardPending = false;
            if (mEditing || composerFocused()) {
                mInputView.clearFocus();
                mInputView.hideCursor();
                return;
            }
            mKeyboardWanted = false;
            mActivity.getSystemService(InputMethodManager.class)
                    .hideSoftInputFromWindow(mInputView.getWindowToken(), 0);
            // Claudex: that one does nothing for a keyboard some other window asked for.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && mActivity.hasWindowFocus()
                    && mInputView.getWindowInsetsController() != null) {
                mInputView.getWindowInsetsController().hide(WindowInsets.Type.ime());
            }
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

    public static native void composerEdited(String session, String text, int seq);

    public static native void composerTouched();

    // Claudex: operation ID + begin/file/end. Empty file paths report a failed read.
    public static native void pasted(long operation, int state, String path);

    public static native void setInsets(int windowTop, int windowLeft, int windowBottom, int windowRight,
            int safeAreaTop, int safeAreaLeft, int safeAreaBottom, int safeAreaRight,
            int keyboardTop, int keyboardLeft, int keyboardBottom, int keyboardRight);

    public void set_imm_data(String text, int cursorPosition, int anchorPosition, int preeditStart, int preeditEnd,
            int curX, int curY, int anchorX, int anchorY, int cursorHeight, int inputType,
            boolean showCursorHandles) {
        mActivity.runOnUiThread(() -> {
            // Enable sends the Slint field data before show_keyboard transfers
            // window focus. Keep it in this view, separate from the chat draft.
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

    public void set_reading_menu(int left, int top, int right, int bottom, String text, String reply, boolean shown) {
        mActivity.runOnUiThread(() -> mInputView.setReadingMenu(left, top, right, bottom, text, reply, shown));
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
            return mActivity.getWindowManager().getCurrentWindowMetrics().getBounds();
        }
        View rootView = rootView();
        return new Rect(rootView.getLeft(), rootView.getTop(), rootView.getRight(), rootView.getBottom());
    }

    // On SDK level < 30, returns the inset for the safe area and the keyboard.
    // On SDK level >= 30, returns the inset for the safe area only.
    public Rect get_safe_area() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return safeArea(mActivity.getWindowManager().getCurrentWindowMetrics().getWindowInsets());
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
        mActivity.runOnUiThread(() -> {
            mInputView.finishActionMenu();
            if (composerFocused()) mComposer.finishSelection();
        });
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
            PastedFiles.failed();
            return null;
        }
    }

    public void set_clipboard(String text) {
        mActivity.runOnUiThread(() -> mActivity.getSystemService(ClipboardManager.class)
                .setPrimaryClip(ClipData.newPlainText(null, text)));
    }
}
