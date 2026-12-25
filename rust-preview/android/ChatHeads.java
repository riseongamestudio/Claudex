package com.riseon.cockdex;

import android.animation.ValueAnimator;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.AdaptiveIconDrawable;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.animation.DecelerateInterpolator;
import android.view.animation.OvershootInterpolator;
import android.widget.FrameLayout;
import android.widget.TextView;
import java.util.ArrayList;

/** The chat heads of Claudex on Android 11 and 12, drawn by the app itself.
 *
 * The system's own bubbles there keep a picture of the bubble a person left
 * for another, and draw it over every app later on; an app can neither see nor
 * clear it. Here every chat has a head, the list has one that is always there,
 * and one panel shows whichever was touched. All calls come on the main thread. */
final class ChatHeads {
    /** The head of the list, among those of the chats. */
    static final String LIST = "list";
    private static final int MOST = 5;

    private static final class Head {
        final String id;
        String title;
        boolean news;
        Drawable face;
        Head(String id, String title) { this.id = id; this.title = title; }
    }

    private final ClaudexApplication app;
    private final Context themed;
    private final WindowManager windows;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final float dp;
    /** Newest first. The list is not among them. */
    private final ArrayList<Head> chats = new ArrayList<>();
    private final Head list = new Head(LIST, "Danh sách chat");

    private FrameLayout stack, row, target, held;
    private TextView words;
    private WindowManager.LayoutParams stackAt;
    private ValueAnimator glide;
    private boolean open, inApp, away = true;
    /** The panel was asked for. A first time takes a second or so, in which the
     * row and the dark behind it already answer, and catch what is touched. */
    private boolean coming;
    private final Runnable never = () -> { coming = false; panel(false); };
    private String chosen = LIST;
    private boolean right;
    private float height = .55f;

    ChatHeads(ClaudexApplication app) {
        this.app = app;
        Context own = app;
        if (Build.VERSION.SDK_INT >= 30) own = app.createDisplayContext(app.getSystemService(android.hardware.display.DisplayManager.class)
                .getDisplay(android.view.Display.DEFAULT_DISPLAY)).createWindowContext(WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY, null);
        themed = own;
        windows = own.getSystemService(WindowManager.class);
        dp = app.getResources().getDisplayMetrics().density;
        SharedPreferences prefs = prefs();
        right = prefs.getBoolean("right", false);
        height = prefs.getFloat("height", .55f);
        away = prefs.getBoolean("away", true);
        try {
            org.json.JSONArray kept = new org.json.JSONArray(prefs.getString("chats", "[]"));
            for (int i = 0; i < kept.length() && i < MOST; i++) {
                String id = ClaudexApplication.canonicalSession(kept.getJSONObject(i).optString("id"));
                if (id == null) continue;
                Head head = new Head(id, kept.getJSONObject(i).optString("title"));
                head.news = kept.getJSONObject(i).optBoolean("news");
                chats.add(head);
            }
        } catch (org.json.JSONException unreadable) { chats.clear(); }
    }

    private SharedPreferences prefs() { return app.getSharedPreferences("native-chat-heads-v1", Context.MODE_PRIVATE); }
    private int px(float value) { return Math.round(value * dp); }

    private void keep() {
        org.json.JSONArray all = new org.json.JSONArray();
        try {
            for (Head head : chats) all.put(new org.json.JSONObject().put("id", head.id).put("title", head.title).put("news", head.news));
        } catch (org.json.JSONException impossible) { return; }
        prefs().edit().putString("chats", all.toString()).putBoolean("right", right).putFloat("height", height).putBoolean("away", away).apply();
    }

    // ---- what the app tells

    /** A chat has news: its head comes to the front, with the words beside it. */
    void news(String id, String title, String text) {
        Head head = find(id);
        if (head == null) head = new Head(id, title);
        else chats.remove(head);
        head.title = title;
        head.face = null;
        head.news = !(open && id.equals(chosen));
        chats.add(0, head);
        while (chats.size() > MOST) chats.remove(chats.size() - 1);
        away = false;
        keep();
        draw();
        if (!open && stack != null) say(title, text);
    }

    /** The panel now shows this chat, or the list when there is none. */
    void reading(String id) {
        Head head = id == null ? null : find(id);
        if (head != null) head.news = false;
        chosen = head == null ? LIST : id;
        keep();
        draw();
    }

    /** The panel came before the person, or left. */
    void panel(boolean shown) {
        if (coming && !shown) return;
        boolean came = coming;
        coming = false;
        main.removeCallbacks(never);
        if (open == shown && !came) return;
        open = shown;
        if (!shown) chosen = LIST;
        draw();
    }

    /** The app itself is on screen, where its heads would only be in the way. */
    void inApp(boolean here) { if (inApp != here) { inApp = here; draw(); } }

    void renew(String id) {
        Head head = find(id);
        if (head != null) { head.face = null; draw(); }
    }

    /** Another pairing, or the permission is gone. */
    void clear() {
        chats.clear(); away = true; open = false; coming = false; chosen = LIST;
        keep();
        draw();
    }

    void turned() { hideWords(); drop(stack); stack = null; drop(row); row = null; draw(); }

    private Head find(String id) {
        for (Head head : chats) if (head.id.equals(id)) return head;
        return null;
    }

    // ---- windows

    private WindowManager.LayoutParams layout(int width, int height, boolean touch) {
        WindowManager.LayoutParams at = new WindowManager.LayoutParams(width, height,
                WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS
                        | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                        | (touch ? 0 : WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE), PixelFormat.TRANSLUCENT);
        at.gravity = Gravity.TOP | Gravity.LEFT;
        at.setTitle("Claudex heads");
        if (Build.VERSION.SDK_INT >= 30) at.setFitInsetsTypes(0);
        if (!touch) at.alpha = .8f;
        return at;
    }

    private void add(View view, WindowManager.LayoutParams at) {
        try { windows.addView(view, at); }
        catch (RuntimeException refused) { android.util.Log.w("ClaudexHeads", "Not allowed over other apps"); }
    }
    private void drop(View view) {
        if (view == null) return;
        try { windows.removeView(view); } catch (RuntimeException gone) { /* Never put there. */ }
    }
    private void move(View view, WindowManager.LayoutParams at) {
        if (view == null || !view.isAttachedToWindow()) return;
        try { windows.updateViewLayout(view, at); } catch (RuntimeException gone) { /* Taken down. */ }
    }

    static Rect screen(WindowManager windows) {
        if (Build.VERSION.SDK_INT >= 30) return new Rect(windows.getMaximumWindowMetrics().getBounds());
        android.graphics.Point size = new android.graphics.Point();
        windows.getDefaultDisplay().getRealSize(size);
        return new Rect(0, 0, size.x, size.y);
    }
    static android.graphics.Insets edges(WindowManager windows) {
        return windows.getMaximumWindowMetrics().getWindowInsets()
                .getInsetsIgnoringVisibility(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
    }
    /** Where the panel begins: under the row of heads. */
    static int panelTop(Context context, WindowManager windows) {
        return edges(windows).top + Math.round(76 * context.getResources().getDisplayMetrics().density);
    }

    private void draw() {
        boolean may = !away && !inApp && app.drawsHeads();
        if (may && open) { hideWords(); drop(stack); stack = null; drawRow(); }
        else {
            drop(row); row = null;
            if (may) drawStack(); else { hideWords(); drop(stack); stack = null; }
        }
    }

    private Drawable face(Head head) {
        if (head.face == null) {
            android.graphics.drawable.Icon icon = head == list
                    ? android.graphics.drawable.Icon.createWithResource(app, app.getApplicationInfo().icon)
                    : NativeBubbleBridge.avatarIcon(app, head.id, head.title);
            head.face = icon.loadDrawable(app);
        }
        return head.face;
    }

    /** One round head, with the dot of something new. */
    private final class HeadView extends View {
        final Head head;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path circle = new Path();
        private final boolean dot;
        HeadView(Head head, boolean dot) {
            super(themed);
            this.head = head; this.dot = dot;
            setContentDescription(head.title);
        }
        @Override protected void onDraw(Canvas canvas) {
            float edge = Math.min(getWidth(), getHeight()), pad = 3 * dp, r = edge / 2 - pad, c = edge / 2;
            paint.setColor(0xff262422);
            paint.setShadowLayer(2.5f * dp, 0, 1 * dp, 0x70000000);
            canvas.drawCircle(c, c, r, paint);
            paint.clearShadowLayer();
            circle.rewind();
            circle.addCircle(c, c, r, Path.Direction.CW);
            canvas.save();
            canvas.clipPath(circle);
            Drawable face = face(head);
            if (face instanceof AdaptiveIconDrawable) {
                // Its layers reach a quarter further on every side.
                int from = Math.round(c - r * 1.5f), to = Math.round(c + r * 1.5f);
                for (Drawable layer : new Drawable[]{((AdaptiveIconDrawable) face).getBackground(), ((AdaptiveIconDrawable) face).getForeground()})
                    if (layer != null) { layer.setBounds(from, from, to, to); layer.draw(canvas); }
            } else if (face != null) { face.setBounds(Math.round(c - r), Math.round(c - r), Math.round(c + r), Math.round(c + r)); face.draw(canvas); }
            canvas.restore();
            if (dot && head.news) {
                float x = c + r * .72f, y = c - r * .72f;
                paint.setColor(0xff191715); canvas.drawCircle(x, y, 7 * dp, paint);
                paint.setColor(0xffd97757); canvas.drawCircle(x, y, 5 * dp, paint);
            }
        }
    }

    // ---- closed: the stack at the edge

    private int size() { return px(60); }
    private int lap() { return px(5); }

    private void drawStack() {
        ArrayList<Head> shown = new ArrayList<>(chats.subList(0, Math.min(2, chats.size())));
        shown.add(list);
        boolean fresh = stack == null;
        if (fresh) {
            stack = new FrameLayout(themed);
            stack.setOnTouchListener(new Drag(null));
            stackAt = layout(size() + 2 * lap(), size() + 2 * lap(), true);
        }
        stack.removeAllViews();
        for (int i = shown.size() - 1; i >= 0; i--) {
            FrameLayout.LayoutParams at = new FrameLayout.LayoutParams(size(), size());
            at.leftMargin = right ? 2 * lap() - i * lap() : i * lap();
            at.topMargin = i * lap();
            HeadView view = new HeadView(shown.get(i), i == 0);
            stack.addView(view, at);
        }
        boolean any = false;
        for (Head head : chats) any |= head.news;
        stack.setContentDescription(any ? "Bong bóng Claudex, có tin mới" : "Bong bóng Claudex");
        if (glide == null || !glide.isRunning()) { Rect rest = rest(); stackAt.x = rest.left; stackAt.y = rest.top; }
        if (fresh) {
            stack.setScaleX(.4f); stack.setScaleY(.4f); stack.setAlpha(0);
            add(stack, stackAt);
            stack.animate().scaleX(1).scaleY(1).alpha(1).setDuration(180).setInterpolator(new DecelerateInterpolator()).start();
        } else move(stack, stackAt);
    }

    private Rect rest() {
        Rect all = screen(windows);
        android.graphics.Insets edge = edges(windows);
        int wide = size() + 2 * lap(), low = edge.top + px(8), high = all.height() - edge.bottom - wide - px(8);
        int x = right ? all.width() - edge.right - wide + px(4) : edge.left - px(4);
        int y = Math.max(low, Math.min(high, Math.round(low + (high - low) * height)));
        return new Rect(x, y, x + wide, y + wide);
    }

    private void glideHome(boolean lively) {
        final int fromX = stackAt.x, fromY = stackAt.y;
        final Rect to = rest();
        glide = ValueAnimator.ofFloat(0, 1);
        glide.setDuration(320);
        glide.setInterpolator(lively ? new OvershootInterpolator(.8f) : new DecelerateInterpolator());
        glide.addUpdateListener(now -> {
            float part = (Float) now.getAnimatedValue();
            stackAt.x = Math.round(fromX + (to.left - fromX) * part);
            stackAt.y = Math.round(fromY + (to.top - fromY) * part);
            move(stack, stackAt);
        });
        glide.start();
    }

    /** Dragging: of the whole stack, or of one head out of the row. */
    private final class Drag implements View.OnTouchListener {
        private final Head one;
        private final int slop = ViewConfiguration.get(themed).getScaledTouchSlop();
        private float downX, downY;
        private int startX, startY;
        private boolean moving, over;
        private WindowManager.LayoutParams at;
        private android.view.VelocityTracker speed;
        Drag(Head one) { this.one = one; }

        @Override public boolean onTouch(View view, MotionEvent event) {
            float x = event.getRawX(), y = event.getRawY();
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = x; downY = y; moving = false; over = false;
                    speed = android.view.VelocityTracker.obtain();
                    if (one == null && glide != null) glide.cancel();
                    view.animate().scaleX(.92f).scaleY(.92f).setDuration(90).start();
                    break;
                case MotionEvent.ACTION_MOVE:
                    if (!moving && Math.hypot(x - downX, y - downY) > slop) begin(view);
                    if (moving) follow(x, y);
                    break;
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_CANCEL:
                    view.animate().scaleX(1).scaleY(1).setDuration(120).start();
                    boolean lifted = event.getActionMasked() == MotionEvent.ACTION_UP, moved = moving;
                    moving = false;
                    float pace = 0;
                    if (speed != null) {
                        speed.computeCurrentVelocity(1000); pace = speed.getXVelocity();
                        speed.recycle(); speed = null;
                    }
                    if (!moved && !lifted) return true;
                    if (!lifted) over = false;
                    // Once the touch is over: a head taken down while it is being
                    // told of one is told of its end too, inside the first.
                    final float thrown = pace;
                    main.post(() -> { if (moved) end(view, thrown); else touched(one); });
                    return true;
                default: break;
            }
            if (speed != null) {
                MotionEvent whole = MotionEvent.obtain(event);
                whole.setLocation(x, y);
                speed.addMovement(whole);
                whole.recycle();
            }
            return true;
        }

        private void begin(View view) {
            if (one == list) return;
            moving = true;
            hideWords();
            if (one == null) at = stackAt;
            else {
                int[] where = new int[2];
                view.getLocationOnScreen(where);
                at = layout(size(), size(), true);
                at.x = where[0]; at.y = where[1];
                held = new FrameLayout(themed);
                held.addView(new HeadView(one, true), new FrameLayout.LayoutParams(size(), size()));
                add(held, at);
                view.setAlpha(0);
            }
            startX = at.x; startY = at.y;
            showTarget();
        }

        private void follow(float x, float y) {
            Rect all = screen(windows);
            float goalX = all.width() / 2f, goalY = targetY();
            boolean near = Math.hypot(x - goalX, y - goalY) < px(88);
            View moved = one == null ? stack : held;
            if (moved == null) return;
            if (near != over) {
                over = near;
                moved.performHapticFeedback(android.view.HapticFeedbackConstants.VIRTUAL_KEY);
                if (target != null) target.getChildAt(0).animate().scaleX(near ? 1.2f : 1).scaleY(near ? 1.2f : 1).setDuration(120).start();
            }
            int wide = at.width;
            at.x = near ? Math.round(goalX - wide / 2f) : Math.round(startX + x - downX);
            at.y = near ? Math.round(goalY - wide / 2f) : Math.round(startY + y - downY);
            move(moved, at);
        }

        private void end(View view, float pace) {
            hideTarget();
            if (one == null) {
                if (over) { away = true; for (Head head : chats) head.news = false; chats.clear(); keep(); draw(); return; }
                Rect all = screen(windows);
                android.graphics.Insets edge = edges(windows);
                right = Math.abs(pace) > 600 * dp ? pace > 0 : at.x + at.width / 2f > all.width() / 2f;
                int low = edge.top + px(8), high = all.height() - edge.bottom - at.width - px(8);
                height = Math.max(0, Math.min(1, (at.y - low) / (float) Math.max(1, high - low)));
                keep();
                glideHome(true);
                drawStack();
            } else {
                drop(held); held = null;
                view.setAlpha(1);
                if (over) {
                    boolean reading = one.id.equals(chosen);
                    chats.remove(one);
                    keep();
                    draw();
                    if (reading) show(LIST);
                }
            }
        }
    }

    private float targetY() { return screen(windows).height() - edges(windows).bottom - px(64); }
    private void showTarget() {
        if (target != null) return;
        target = new FrameLayout(themed);
        View cross = new View(themed) {
            private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
            @Override protected void onDraw(Canvas canvas) {
                float c = getWidth() / 2f, arm = 9 * dp;
                paint.setStyle(Paint.Style.FILL); paint.setColor(0xff262422); canvas.drawCircle(c, c, c - dp, paint);
                paint.setStyle(Paint.Style.STROKE); paint.setStrokeCap(Paint.Cap.ROUND);
                paint.setStrokeWidth(dp); paint.setColor(0x40ffffff); canvas.drawCircle(c, c, c - dp, paint);
                paint.setStrokeWidth(2.2f * dp); paint.setColor(0xfff2efea);
                canvas.drawLine(c - arm, c - arm, c + arm, c + arm, paint);
                canvas.drawLine(c - arm, c + arm, c + arm, c - arm, paint);
            }
        };
        target.addView(cross, new FrameLayout.LayoutParams(px(64), px(64), Gravity.CENTER));
        WindowManager.LayoutParams at = layout(px(96), px(96), false);
        at.x = screen(windows).width() / 2 - px(48);
        at.y = Math.round(targetY()) - px(48);
        add(target, at);
        cross.setTranslationY(px(40)); cross.setAlpha(0);
        cross.animate().translationY(0).alpha(1).setDuration(160).start();
    }
    private void hideTarget() { drop(target); target = null; }

    // ---- the words beside the stack

    private final Runnable quiet = this::hideWords;
    private void say(String title, String text) {
        hideWords();
        words = new TextView(themed);
        android.text.SpannableStringBuilder all = new android.text.SpannableStringBuilder(title);
        all.setSpan(new android.text.style.StyleSpan(android.graphics.Typeface.BOLD), 0, all.length(), 0);
        all.append('\n').append(text.length() > 160 ? text.substring(0, 160) : text);
        words.setText(all);
        words.setTextColor(0xfff2efea);
        words.setTextSize(13.5f);
        words.setMaxLines(3);
        words.setEllipsize(android.text.TextUtils.TruncateAt.END);
        words.setPadding(px(14), px(10), px(14), px(10));
        android.graphics.drawable.GradientDrawable back = new android.graphics.drawable.GradientDrawable();
        back.setColor(0xff262422); back.setCornerRadius(16 * dp); back.setStroke(Math.max(1, px(.7f)), 0x30ffffff);
        words.setBackground(back);
        Rect all_ = screen(windows), rest = rest();
        int most = Math.min(px(280), all_.width() - size() - px(40));
        words.setMaxWidth(most);
        words.measure(View.MeasureSpec.makeMeasureSpec(most, View.MeasureSpec.AT_MOST), View.MeasureSpec.UNSPECIFIED);
        WindowManager.LayoutParams at = layout(words.getMeasuredWidth(), words.getMeasuredHeight(), true);
        at.x = right ? rest.left - px(6) - at.width : rest.right + px(2);
        at.y = rest.top + (size() - at.height) / 2;
        words.setOnClickListener(tapped -> touched(null));
        words.setAlpha(0); words.setTranslationX(px(right ? 12 : -12));
        add(words, at);
        words.animate().alpha(1).translationX(0).setDuration(180).start();
        main.postDelayed(quiet, 6000);
    }
    private void hideWords() { main.removeCallbacks(quiet); drop(words); words = null; }

    // ---- open: the row above the panel

    private void drawRow() {
        boolean fresh = row == null;
        if (fresh) {
            row = new FrameLayout(themed);
            row.setOnClickListener(tapped -> { if (!coming) shut(); });
        }
        row.removeAllViews();
        ArrayList<Head> all = new ArrayList<>();
        all.add(list);
        all.addAll(chats);
        int wide = screen(windows).width(), step = Math.min(px(64), (wide - px(16)) / all.size());
        int left = (wide - step * all.size()) / 2, top = edges(windows).top + px(8);
        for (int i = 0; i < all.size(); i++) {
            Head head = all.get(i);
            HeadView view = new HeadView(head, true);
            float full = head.id.equals(chosen) ? 1 : .8f;
            FrameLayout.LayoutParams at = new FrameLayout.LayoutParams(size(), size());
            at.leftMargin = left + i * step + (step - size()) / 2;
            at.topMargin = top;
            FrameLayout place = new FrameLayout(themed);
            place.setOnTouchListener(new Drag(head));
            place.setContentDescription(head.title);
            view.setScaleX(full); view.setScaleY(full); view.setAlpha(full == 1 ? 1 : .75f);
            place.addView(view, new FrameLayout.LayoutParams(size(), size()));
            row.addView(place, at);
            if (fresh) {
                place.setScaleX(.5f); place.setScaleY(.5f); place.setAlpha(0);
                place.animate().scaleX(1).scaleY(1).alpha(1).setStartDelay(i * 25L).setDuration(180)
                        .setInterpolator(new DecelerateInterpolator()).start();
            }
        }
        row.setBackgroundColor(coming ? 0x99000000 : 0);
        WindowManager.LayoutParams at = layout(wide, coming ? screen(windows).height() : panelTop(app, windows), true);
        if (fresh) {
            row.setAlpha(0);
            add(row, at);
            row.animate().alpha(1).setDuration(120).start();
        } else move(row, at);
    }

    /** null: the stack itself, which opens on the chat with news. */
    private void touched(Head head) {
        hideWords();
        if (head == null) {
            Head first = chats.isEmpty() ? list : chats.get(0);
            show(first.news ? first.id : LIST);
        } else if (open && head.id.equals(chosen)) shut();
        else show(head.id);
    }

    private void show(String id) {
        app.askPanel(id.equals(LIST) ? null : id);
        chosen = id;
        if (!open) {
            open = coming = true;
            main.postDelayed(never, 5000);
        }
        draw();
        Intent panel = new Intent(app, ClaudexApplication.HeadsPanel.class).setAction(Intent.ACTION_VIEW)
                .putExtra("bubbleList", "1").putExtra("bubbleSheet", "1").putExtra("noticeOwner", app.nativePeerOwner())
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        try {
            app.startActivity(panel, android.app.ActivityOptions.makeCustomAnimation(app, R.anim.heads_in, 0).toBundle());
        } catch (RuntimeException refused) { android.util.Log.w("ClaudexHeads", "Panel unavailable"); }
    }

    private void shut() { app.sendBroadcast(new Intent(ClaudexApplication.HeadsPanel.SHUT).setPackage(app.getPackageName())); }
}
