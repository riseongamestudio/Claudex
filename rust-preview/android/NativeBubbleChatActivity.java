package com.riseon.cockdex;

import android.app.Activity;
import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ValueAnimator;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.ScrollView;
import android.widget.TextView;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import java.util.HashSet;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.Set;
import java.util.TreeMap;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Native Android bubble conversation, never a second Slint NativeActivity.
 * Only this surface's views/lifecycle are owned here. Main task is untouched. */
public class NativeBubbleChatActivity extends Activity {
    private static final String JOURNAL = "native-cockdex-bubble-chat-v1";
    private static final Object WRITES = new Object();
    private static final Set<String> SENDING = new HashSet<>();
    private static final LinkedHashMap<String, SavedTimeline> TIMELINES = new LinkedHashMap<>();
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService io = Executors.newSingleThreadExecutor();
    // Media never queues behind history/answer/send, and at most one visible
    // tile plus one explicitly opened viewer can be pending.
    private final java.util.concurrent.ThreadPoolExecutor mediaIo = new java.util.concurrent.ThreadPoolExecutor(
            1, 1, 0L, java.util.concurrent.TimeUnit.MILLISECONDS,
            new java.util.concurrent.ArrayBlockingQueue<Runnable>(2));
    private final TreeMap<Long, ArrayList<MediaTile>> mediaTiles = new TreeMap<>();
    private boolean mediaBusy;
    private long mediaRequest;
    private volatile long mediaRevision;
    private MediaLoad viewerLoad;
    private android.app.Dialog imageDialog;
    private ZoomImage imageViewer;
    private MediaTile viewedTile;
    private static native String imagePath(android.content.Context context, String key, String thread, long pos, int index);
    private final TreeMap<Long, JSONObject> rows = new TreeMap<>();
    private final TreeMap<Long, LinearLayout> messageViews = new TreeMap<>();
    private final TreeMap<Long, LinearLayout> groupHeaders = new TreeMap<>();
    private final TreeMap<Long, ValueAnimator> groupAnimations = new TreeMap<>();
    private final TreeMap<Long, ValueAnimator> foldAnimations = new TreeMap<>();
    private String session, owner, scope;
    private SharedPreferences journal;
    private LinearLayout messages, questionCards;
    private ScrollView scroll;
    private TextView status;
    private EditText composer;
    private android.widget.ImageView avatarView;
    private Button send, check;
    private boolean resumed, closed, loading, sending, more, restoring;
    private volatile String acceptedDraft;
    private String questionFingerprint = "";
    private boolean readingQuestions, answering;
    private boolean initialQuestionFocus, olderWanted, adjustingScroll;
    private long retryOlderAt;
    private int scrollRevision, fillBudget;
    private volatile int generation;
    private long first = -1;
    private JSONObject loadedReadRevision;
    private String acknowledgedRead = "", attemptedRead = "";
    private long readAttemptAt;
    private boolean acknowledgingRead;
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            if (!resumed || closed) return;
            if (!loading && !sending && !tryOlder()) refresh(false);
            refreshQuestions();
            main.postDelayed(this, 5000);
        }
    };
    private static final class SavedTimeline {
        final TreeMap<Long, JSONObject> rows;
        final int y;
        final boolean more;
        SavedTimeline(TreeMap<Long, JSONObject> rows, int y, boolean more) {
            this.rows = new TreeMap<>(rows); this.y = y; this.more = more;
        }
    }

    /** Wrap short messages, with a stable upper bound even in a wide window. */
    private final class MessageCard extends LinearLayout {
        MessageCard() { super(NativeBubbleChatActivity.this); }
        @Override protected void onMeasure(int widthSpec, int heightSpec) {
            int mode=View.MeasureSpec.getMode(widthSpec),size=View.MeasureSpec.getSize(widthSpec);
            int bounded=mode==View.MeasureSpec.UNSPECIFIED?dp(640):Math.min(size,dp(640));
            super.onMeasure(View.MeasureSpec.makeMeasureSpec(bounded,
                    mode==View.MeasureSpec.UNSPECIFIED?View.MeasureSpec.AT_MOST:mode),heightSpec);
        }
    }

    static String canonicalSession(String value) {
        if (value == null || !value.matches("[a-fA-F0-9]{8}-[a-fA-F0-9]{4}-[a-fA-F0-9]{4}-[a-fA-F0-9]{4}-[a-fA-F0-9]{12}")) return null;
        try { return UUID.fromString(value).toString(); }
        catch (IllegalArgumentException invalid) { return null; }
    }

    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        journal = getSharedPreferences(JOURNAL, MODE_PRIVATE);
        accept(getIntent());
        if(!isFinishing())NativeBubbleBridge.observeAvatar(this);
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        accept(intent);
    }

    private void accept(Intent intent) {
        saveDraft();
        saveTimeline();
        generation++;
        clearMedia();
        // Request flags belong to the current view generation. Older queued
        // callbacks may settle their own journals, but cannot disable or unlock
        // another conversation after Android delivers a new bubble intent.
        loading = false; sending = false; readingQuestions = false; answering = false;
        String next = canonicalSession(intent == null ? null : intent.getStringExtra("bubbleSession"));
        String nextOwner = intent == null ? null : intent.getStringExtra("noticeOwner");
        if (next == null || !app().acceptsNoticeOwner(nextOwner)) { finish(); return; }
        session = next;
        owner = nextOwner;
        scope = owner + ":" + session + ":";
        rows.clear(); first = -1; more = false; acceptedDraft = null; questionFingerprint = "";
        loadedReadRevision = null; acknowledgedRead = ""; attemptedRead = "";
        readAttemptAt = 0; acknowledgingRead = false;
        SavedTimeline retained = TIMELINES.get(scope);
        initialQuestionFocus = retained == null;
        olderWanted = false; adjustingScroll = false; retryOlderAt = 0; scrollRevision = 0; fillBudget=3;
        if (retained != null) { rows.putAll(retained.rows); more = retained.more; first = rows.isEmpty() ? -1 : rows.firstKey(); }
        buildViews();
        renderMessages();
        if (retained != null) beforeFrame(() -> moveTo(retained.y));
        refresh(false);
        refreshQuestions();
        checkReceipt();
    }

    private ClaudexApplication app() { return (ClaudexApplication)getApplication(); }
    private boolean owned() { return owner != null && app().acceptsNoticeOwner(owner); }
    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }

    private Button button(String title, String description) {
        Button button = new Button(this);
        button.setText(title); button.setAllCaps(false);
        int[][] states={{-android.R.attr.state_enabled},{}};
        button.setTextColor(new ColorStateList(states,new int[]{0xffa18e7d,0xfff8eee5}));
        button.setTextSize(14);
        button.setMinHeight(dp(48)); button.setMinimumWidth(dp(48));
        button.setContentDescription(description);
        GradientDrawable fill=new GradientDrawable();
        fill.setCornerRadius(dp(14));
        fill.setColor(new ColorStateList(states,new int[]{0xff302721,0xff59412e}));
        button.setBackground(new RippleDrawable(ColorStateList.valueOf(0x32ffbb77),fill,null));
        return button;
    }

    private RippleDrawable surface(int color, int radius) {
        GradientDrawable background = new GradientDrawable();
        background.setColor(color); background.setCornerRadius(dp(radius));
        return new RippleDrawable(ColorStateList.valueOf(0x22ffbb77), background, null);
    }

    private RippleDrawable messageSurface(boolean rightSide, boolean peer) {
        GradientDrawable background=new GradientDrawable();
        background.setColor(peer?(rightSide?0xff24332e:0xff382a20):(rightSide?0xff473426:0xff2d2721));
        float round=dp(12),tail=dp(3);
        background.setCornerRadii(new float[]{round,round,round,round,
                rightSide?tail:round,rightSide?tail:round,
                rightSide?round:tail,rightSide?round:tail});
        return new RippleDrawable(ColorStateList.valueOf(0x22ffbb77),background,null);
    }

    private String title() {
        try {
            JSONObject bubble = new JSONObject(getSharedPreferences("native-cockdex-bubbles-v1", MODE_PRIVATE).getString(session, "{}"));
            if (session.equals(bubble.optString("session")) && owner.equals(bubble.optString("owner")))
                return bubble.optString("title", "Claudex").replaceFirst(" · Cần trả lời$", "");
        } catch (JSONException ignored) { }
        return "Claudex";
    }

    private void buildViews() {
        cancelFoldAnimations();
        messageViews.clear();
        groupHeaders.clear();
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(0xff211b17);
        root.setPadding(dp(12), dp(8), dp(12), dp(8));
        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        avatarView = new android.widget.ImageView(this);
        avatarView.setImageIcon(NativeBubbleBridge.avatarIcon(this,session,title()));
        avatarView.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        LinearLayout.LayoutParams avatarLayout=new LinearLayout.LayoutParams(dp(36),dp(36));avatarLayout.rightMargin=dp(10);
        header.addView(avatarView,avatarLayout);
        TextView title = new TextView(this);
        title.setText(title()); title.setTextColor(0xfff8eee5); title.setTextSize(18);
        title.setTypeface(null, Typeface.BOLD); title.setMaxLines(2);
        title.setEllipsize(android.text.TextUtils.TruncateAt.END);
        if (android.os.Build.VERSION.SDK_INT>=28) title.setAccessibilityHeading(true);
        header.addView(title, new LinearLayout.LayoutParams(0, -2, 1));
        Button collapse = button("−", "Thu gọn cuộc trò chuyện, giữ nguyên phiên");
        header.addView(collapse, new LinearLayout.LayoutParams(dp(48), dp(48)));
        collapse.setOnClickListener(view -> onBackPressed());
        root.addView(header, new LinearLayout.LayoutParams(-1, -2));
        status = new TextView(this) {
            @Override protected void onTextChanged(CharSequence text,int start,int before,int count) {
                super.onTextChanged(text,start,before,count);
                setVisibility(text==null || text.length()==0?View.GONE:View.VISIBLE);
            }
        };
        status.setTextColor(0xffffbb77); status.setTextSize(12);
        status.setPadding(dp(2), dp(4), dp(2), dp(6)); status.setText("Đang đọc cuộc trò chuyện…");
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        root.addView(status, new LinearLayout.LayoutParams(-1, -2));
        scroll = new ScrollView(this); scroll.setFillViewport(true);
        // Keep the thumb in the outer margin, clear of both sides of the chat.
        scroll.setScrollBarSize(dp(3));
        if (android.os.Build.VERSION.SDK_INT>=29) {
            GradientDrawable thumb=new GradientDrawable();
            thumb.setColor(0x99d7b596);thumb.setCornerRadius(dp(2));
            thumb.setSize(dp(3),dp(28));
            scroll.setVerticalScrollbarThumbDrawable(thumb);
        }
        scroll.setOnScrollChangeListener((view,x,y,oldX,oldY) -> {
            if (view!=scroll || adjustingScroll || !resumed || closed || !more) return;
            if (y>prefetchEdge()) olderWanted=false;
            else if (y<oldY) {
                olderWanted=true;
                tryOlder();
            }
        });
        scroll.setOnTouchListener((view,event) -> {
            if(event.getActionMasked()==android.view.MotionEvent.ACTION_DOWN){
                initialQuestionFocus=false;
                scrollRevision++;
                if (more && !scroll.canScrollVertically(-1) && !scroll.canScrollVertically(1)) {
                    fillBudget=3;
                    olderWanted=true;
                    tryOlder();
                }
            }
            return false;
        });
        LinearLayout timeline = new LinearLayout(this); timeline.setOrientation(LinearLayout.VERTICAL);
        timeline.setPadding(dp(6),0,dp(6),0);
        questionCards = new LinearLayout(this); questionCards.setOrientation(LinearLayout.VERTICAL);
        messages = new LinearLayout(this); messages.setOrientation(LinearLayout.VERTICAL);
        timeline.addView(questionCards, new LinearLayout.LayoutParams(-1, -2));
        timeline.addView(messages, new LinearLayout.LayoutParams(-1, -2));
        scroll.addView(timeline, new ScrollView.LayoutParams(-1, -2));
        scroll.getViewTreeObserver().addOnScrollChangedListener(this::acknowledgeVisible);
        scroll.getViewTreeObserver().addOnScrollChangedListener(this::loadVisibleMedia);
        scroll.addOnLayoutChangeListener((v,l,t,r,b,ol,ot,or,ob) -> scheduleMedia());
        LinearLayout.LayoutParams scrollLayout=new LinearLayout.LayoutParams(-1,0,1);
        scrollLayout.leftMargin=scrollLayout.rightMargin=-dp(6);
        root.addView(scroll, scrollLayout);
        check = button("Kiểm tra biên nhận", "Chỉ đọc biên nhận của tin đang chờ, không gửi lại");
        check.setOnClickListener(view -> checkReceipt());
        root.addView(check, new LinearLayout.LayoutParams(-1, dp(48)));
        LinearLayout toolbar = new LinearLayout(this); toolbar.setGravity(Gravity.BOTTOM);
        composer = new EditText(this); composer.setTextColor(0xfff8eee5); composer.setHintTextColor(0xffb5a18e);
        composer.setTextSize(15); composer.setHint("Nhắn vào phiên này…"); composer.setMaxLines(5); composer.setMinLines(1);
        composer.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_FLAG_MULTI_LINE | android.text.InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        composer.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        composer.setContentDescription("Nội dung phản hồi trực tiếp trong bong bóng");
        composer.setBackground(surface(0xff342a22, 16)); composer.setPadding(dp(12), dp(10), dp(12), dp(10));
        toolbar.addView(composer, new LinearLayout.LayoutParams(0, -2, 1));
        send = button("Gửi", "Gửi một lần vào đúng cuộc trò chuyện");
        LinearLayout.LayoutParams sendLayout = new LinearLayout.LayoutParams(dp(64), dp(52)); sendLayout.leftMargin = dp(6);
        toolbar.addView(send, sendLayout); send.setOnClickListener(view -> sendOnce());
        root.addView(toolbar, new LinearLayout.LayoutParams(-1, -2));
        restoring = true; composer.setText(journal.getString(scope + "draft", "")); restoring = false;
        composer.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) { }
            public void onTextChanged(CharSequence s, int start, int before, int count) { if (!restoring) acceptedDraft = null; updateControls(); }
            public void afterTextChanged(Editable text) { if (!restoring) saveDraft(); }
        });
        setTitle(title()); setContentView(root); updateControls();
    }

    private void saveDraft() {
        if (journal != null && scope != null && composer != null && owned()) {
            synchronized (WRITES) {
                String text = composer.getText().toString();
                if (text.equals(acceptedDraft)) return;
                journal.edit().putString(scope + "draft", text).apply();
            }
        }
    }

    private void saveTimeline() {
        if (scope == null || scroll == null || !owned()) return;
        TIMELINES.remove(scope);
        TIMELINES.put(scope, new SavedTimeline(rows, scroll.getScrollY(), more));
        while (TIMELINES.size() > 4) TIMELINES.remove(TIMELINES.keySet().iterator().next());
    }

    private void updateControls() {
        if (send == null) return;
        boolean pending = !journal.getString(scope + "operation", "").isEmpty();
        boolean inFlight;
        synchronized (WRITES) { inFlight = SENDING.contains(scope); }
        // The old activity can still be doing preflight before its operation is
        // journaled. Preserve that exact draft across same-thread recreation.
        send.setEnabled(owned() && !sending && !inFlight && !pending && !composer.getText().toString().trim().isEmpty());
        composer.setEnabled(owned() && !sending && !inFlight && !pending);
        check.setVisibility(pending ? View.VISIBLE : View.GONE);
        check.setEnabled(owned() && !sending);
    }

    private int prefetchEdge() { return Math.max(dp(240), scroll.getHeight()*2); }

    private boolean tryOlder() {
        if (!olderWanted || !more || !resumed || closed || loading || sending || first<0
                || scroll.getScrollY()>prefetchEdge() || android.os.SystemClock.elapsedRealtime()<retryOlderAt) return false;
        olderWanted=false;
        refresh(true);
        return true;
    }

    private void beforeFrame(Runnable action) {
        final ScrollView current=scroll;
        final int ticket=generation;
        current.getViewTreeObserver().addOnPreDrawListener(new android.view.ViewTreeObserver.OnPreDrawListener(){
            public boolean onPreDraw() {
                current.getViewTreeObserver().removeOnPreDrawListener(this);
                if(!closed && ticket==generation && current==scroll) action.run();
                return true;
            }
        });
        current.invalidate();
    }

    private void moveTo(int y) {
        adjustingScroll=true;
        try { scroll.scrollTo(0,Math.max(0,y)); }
        finally { adjustingScroll=false; }
    }

    // Capture at delivery, not request time. Preserve the actual visible row
    // through a prepend even when rows below it also change height.
    private void anchorTimeline(boolean tail) {
        final int revision=scrollRevision;
        int y=scroll.getScrollY(), top=messages.getTop();
        View firstVisible=null;
        if (!tail && y>=top) {
            for (int i=0;i<messages.getChildCount();i++) {
                View child=messages.getChildAt(i);
                if (child.getVisibility()==View.VISIBLE && top+child.getBottom()>y) { firstVisible=child; break; }
            }
        }
        final View anchor=firstVisible;
        final int offset=anchor==null?0:top+anchor.getTop()-y;
        beforeFrame(() -> {
            if (revision==scrollRevision) {
                if (tail) moveTo(scroll.getChildAt(0).getHeight()-scroll.getHeight());
                else if (anchor!=null && anchor.getParent()==messages) moveTo(messages.getTop()+anchor.getTop()-offset);
            }
            if (more && fillBudget>0 && !loading && scroll.getHeight()>0
                    && scroll.getChildAt(0).getHeight()<=scroll.getHeight()) {
                fillBudget--;
                olderWanted=true;
                tryOlder();
            }
            acknowledgeVisible();
        });
    }

    private JSONObject rpc(JSONObject body, String expectedOwner) throws Exception {
        if (!app().acceptsNoticeOwner(expectedOwner)) throw new SecurityException();
        String key = app().nativeSavedPeer();
        if (key == null || !expectedOwner.equals(ClaudexApplication.peerOwner(key))) throw new SecurityException();
        System.loadLibrary("claudex_native_ui");
        String raw = NativeBubbleBridge.request(key, body.toString());
        if (!app().acceptsNoticeOwner(expectedOwner)) throw new SecurityException();
        if (raw == null || raw.length() > 2100000) throw new IllegalStateException();
        JSONObject reply = new JSONObject(raw);
        if (!body.optString("thread").equals(reply.optString("thread"))) throw new SecurityException();
        if (reply.has("error") && !reply.isNull("error") && !"send".equals(body.optString("action"))) throw new IllegalStateException();
        return reply;
    }

    private void refresh(boolean previous) {
        if (!owned()) { finish(); return; }
        if (closed || loading || sending || (previous && (first < 0 || !more))) return;
        loading = true; updateControls();
        final String target = session, expectedOwner = owner;
        final int ticket = generation;
        final long before = first;
        final long after = rows.isEmpty() ? -1 : rows.lastKey();
        final JSONArray watch = new JSONArray();
        for (JSONObject row : rows.descendingMap().values()) {
            String call = row.optString("call_id");
            if ("running".equals(row.optString("status")) && !call.isEmpty() && watch.length() < 32) watch.put(call);
        }
        io.execute(() -> {
            JSONObject reply = null;
            try {
                JSONObject request = new JSONObject().put("action", "history").put("thread", target).put("session", true).put("limit", 32);
                if (previous) request.put("before", before);
                else if (after >= 0) { request.put("after", after); if (watch.length() > 0) request.put("watch", watch); }
                reply = rpc(request, expectedOwner);
                if (reply.optJSONArray("messages") == null) throw new IllegalStateException();
            } catch (Exception | LinkageError unavailable) { reply = null; }
            final JSONObject result = reply;
            main.post(() -> {
                if (!same(ticket, target, expectedOwner)) return;
                loading = false;
                if (result == null) {
                    if (previous) {
                        olderWanted=scroll.getScrollY()<=prefetchEdge();
                        retryOlderAt=android.os.SystemClock.elapsedRealtime()+5000;
                    }
                    status.setText("Chưa đọc được máy tính. Đang giữ nội dung đã tải."); updateControls(); return;
                }
                JSONArray data = result.optJSONArray("messages");
                int oldHeight = scroll.getChildAt(0).getHeight(), oldY = scroll.getScrollY();
                boolean follow = oldHeight - (oldY + scroll.getHeight()) < dp(72);
                boolean changed = rows.isEmpty();
                JSONArray updates = result.optJSONArray("updates");
                if (updates != null) for (int i=0;i<updates.length();i++) {
                    JSONObject row=updates.optJSONObject(i);
                    if(row==null||row.optLong("pos",-1)<0)continue;
                    if(mergeRow(row))changed=true;
                }
                for (int i = 0; i < data.length(); i++) {
                    JSONObject row = data.optJSONObject(i);
                    if (row == null || !row.has("pos") || row.optLong("pos", -1) < 0) continue;
                    if(mergeRow(row))changed=true;
                }
                first = rows.isEmpty() ? -1 : rows.firstKey();
                if (previous || after < 0) more = result.optBoolean("more") && (!previous || first<before);
                if (previous) olderWanted=false;
                if (changed) {
                    anchorTimeline(!previous && (follow || after<0) && (!initialQuestionFocus || questionCards.getChildCount()==0));
                    renderMessages();
                }
                status.setText(result.optBoolean("compacting") ? "Đang rút gọn ngữ cảnh…" : journal.getString(scope + "operation", "").isEmpty() ? "" : "Tin đang chờ xác nhận. Không gửi lại tự động.");
                updateControls();
                // A delta with more pages has not rendered the latest revision yet.
                if (!previous && (after < 0 || !result.optBoolean("more"))) {
                    JSONObject metadata = result.optJSONObject("session");
                    loadedReadRevision = metadata == null ? null : metadata.optJSONObject("read_revision");
                    scroll.post(this::acknowledgeVisible);
                }
                if (!previous && after >= 0 && result.optBoolean("more") && data.length() > 0 && resumed) refresh(false);
                else if (olderWanted) tryOlder();
            });
        });
    }

    // Retain the exact row object for repeated polling responses. Media binds
    // and their in-flight guards must not be invalidated by equal JSON whose
    // object key order happens to differ.
    private static boolean sameJson(Object left,Object right) {
        if(left==right)return true;
        if(left instanceof JSONObject && right instanceof JSONObject) {
            JSONObject a=(JSONObject)left,b=(JSONObject)right;
            if(a.length()!=b.length())return false;
            java.util.Iterator<String> keys=a.keys();
            while(keys.hasNext()){String key=keys.next();if(!b.has(key) || !sameJson(a.opt(key),b.opt(key)))return false;}
            return true;
        }
        if(left instanceof JSONArray && right instanceof JSONArray) {
            JSONArray a=(JSONArray)left,b=(JSONArray)right;
            if(a.length()!=b.length())return false;
            for(int i=0;i<a.length();i++)if(!sameJson(a.opt(i),b.opt(i)))return false;
            return true;
        }
        return left!=null && left.equals(right);
    }

    private boolean mergeRow(JSONObject row) {
        long position=row.optLong("pos");
        if(sameJson(rows.get(position),row))return false;
        rows.put(position,row);return true;
    }

    /** A read receipt belongs to content actually shown at the end of this focused surface. */
    private void acknowledgeVisible() {
        if (!resumed || closed || !owned() || !hasWindowFocus() || loading || acknowledgingRead
                || loadedReadRevision == null || scroll == null || scroll.getChildCount() == 0
                || scroll.getChildAt(0).getHeight() - scroll.getScrollY() - scroll.getHeight() > dp(16)) return;
        final JSONObject revision = loadedReadRevision;
        if (!(revision.opt("generation") instanceof String) || !(revision.opt("position") instanceof Number)
                || revision.optLong("position", -1) < 0) return;
        final String signature = revision.toString();
        long now = android.os.SystemClock.elapsedRealtime();
        if (signature.equals(acknowledgedRead) || (signature.equals(attemptedRead) && now - readAttemptAt < 5000)) return;
        final String target = session, expectedOwner = owner;
        final int ticket = generation;
        acknowledgingRead = true; attemptedRead = signature; readAttemptAt = now;
        io.execute(() -> {
            boolean accepted = false;
            try {
                accepted = rpc(new JSONObject().put("action", "mark_read").put("thread", target)
                        .put("read_revision", revision), expectedOwner).optBoolean("ok");
            } catch (Exception | LinkageError unavailable) { /* A later focused refresh can retry this exact revision. */ }
            final boolean result = accepted;
            main.post(() -> {
                if (!same(ticket, target, expectedOwner)) return;
                acknowledgingRead = false;
                if (result) acknowledgedRead = signature;
            });
        });
    }

    private static final class ToolRun {
        final long id;
        long last;
        int count;
        boolean known, failed, running, folded;
        double seconds;
        ToolRun(long first) { id=first; }
        void add(long key,JSONObject row) {
            last=key;count++;
            String status=row.optString("status");
            failed|="failed".equals(status);
            running|="running".equals(status);
            double t=row.optDouble("seconds",-1);
            if(Double.isFinite(t) && t>=0 && (t>0 || !"running".equals(status))) {
                known=true;seconds+=t;
            }
        }
        String caption() {
            String elapsed=!known?"":seconds<1?Math.round(seconds*1000)+"\u00a0ms":
                    seconds<60?String.format(java.util.Locale.ROOT,"%.1f\u00a0s",seconds):
                    String.format(java.util.Locale.ROOT,"%dm %02ds",(long)seconds/60,(long)seconds%60);
            return count+" thao tác"+(elapsed.isEmpty()?"":"  ·  "+elapsed)
                    +(failed?"  ·  Có lỗi":running?"  ·  Đang chạy":"");
        }
    }

    private TreeMap<Long,ToolRun> toolRuns() {
        TreeMap<Long,ToolRun> runs=new TreeMap<>();
        ToolRun current=null;
        for(java.util.Map.Entry<Long,JSONObject> item:rows.entrySet()) {
            JSONObject row=item.getValue();
            if(row.optJSONObject("communication")!=null || row.optString("tool").isEmpty()) {
                current=null;continue;
            }
            if(current==null)current=new ToolRun(item.getKey());
            current.add(item.getKey(),row);
            if(current.count==2)runs.put(current.id,current);
        }
        return runs;
    }

    // A prepended page can extend the first run. Move its existing header and
    // preserve expansion instead of replacing the user's visible anchor.
    private void reconcileHeaders(TreeMap<Long,ToolRun> runs) {
        for(Long prior:new ArrayList<>(groupHeaders.keySet())) {
            LinearLayout header=groupHeaders.get(prior);
            ToolRun old=(ToolRun)header.getTag();
            ToolRun same=runs.get(prior);
            if(same!=null && same.last==old.last)continue;
            ValueAnimator animator=groupAnimations.remove(prior);
            if(animator!=null) {
                animator.cancel();
                for(LinearLayout child:messageViews.subMap(prior,true,old.last,true).values())
                    groupHeight(child,1f,0,true);
            }
            if(same!=null)continue;
            groupHeaders.remove(prior);
            java.util.Map.Entry<Long,ToolRun> earlier=runs.floorEntry(prior);
            if(earlier!=null && earlier.getValue().last>=prior && !groupHeaders.containsKey(earlier.getKey())) {
                groupHeaders.put(earlier.getKey(),header);
                journal.edit().putBoolean(scope+"group:"+earlier.getKey(),old.folded).apply();
            } else messages.removeView(header);
        }
    }

    private void renderGroup(ToolRun run,int index) {
        LinearLayout header=groupHeaders.get(run.id);
        if(header==null) {
            header=new MessageCard();header.setGravity(Gravity.CENTER_VERTICAL);
            header.setPadding(dp(12),0,0,0);header.setBackground(surface(0xff302821,12));
            TextView caption=label("",14,0xffead7bf);
            caption.setTypeface(null,Typeface.BOLD);
            header.addView(caption,new LinearLayout.LayoutParams(0,-2,1));
            header.addView(new Disclosure(),new LinearLayout.LayoutParams(dp(48),dp(48)));
            LinearLayout.LayoutParams params=new LinearLayout.LayoutParams(-1,-2);
            params.bottomMargin=dp(8);params.rightMargin=dp(16);
            messages.addView(header,index,params);groupHeaders.put(run.id,header);
        }
        final String key=scope+"group:"+run.id;
        run.folded=journal.getBoolean(key,true);
        header.setTag(run);
        TextView caption=(TextView)header.getChildAt(0);
        String title=run.caption();
        if(!title.contentEquals(caption.getText()))caption.setText(title);
        caption.setTextColor(run.failed?0xffffaa92:run.running?0xffffc680:0xffead7bf);
        Button toggle=(Button)header.getChildAt(1);
        if(!groupAnimations.containsKey(run.id))foldLabel(toggle,run.folded,false);
        final int ticket=generation;
        final String source=session,expectedOwner=owner;
        toggle.setOnClickListener(view -> {
            if(!same(ticket,source,expectedOwner))return;
            initialQuestionFocus=false;
            run.folded=!run.folded;
            journal.edit().putBoolean(key,run.folded).apply();
            foldLabel(toggle,run.folded,true);
            animateGroup(run);
        });
        header.setOnClickListener(v -> toggle.performClick());
    }

    private void groupHeight(LinearLayout child,float fraction,int full,boolean settled) {
        LinearLayout.LayoutParams size=(LinearLayout.LayoutParams)child.getLayoutParams();
        size.height=settled?-2:Math.round(full*fraction);
        size.bottomMargin=settled?dp(8):Math.round(dp(8)*fraction);
        child.setLayoutParams(size);
        child.setAlpha(settled?1f:fraction);
        child.setVisibility(settled && fraction==0f?View.GONE:View.VISIBLE);
    }

    private void animateGroup(ToolRun run) {
        ValueAnimator prior=groupAnimations.remove(run.id);
        float from=prior==null?(run.folded?1f:0f):(Float)prior.getAnimatedValue();
        if(prior!=null)prior.cancel();
        ArrayList<LinearLayout> children=new ArrayList<>(messageViews.subMap(run.id,true,run.last,true).values());
        int[] heights=new int[children.size()];
        for(int i=0;i<children.size();i++) {
            LinearLayout child=children.get(i);
            child.measure(View.MeasureSpec.makeMeasureSpec(Math.max(1,messages.getWidth()-dp(16)),View.MeasureSpec.AT_MOST),
                    View.MeasureSpec.makeMeasureSpec(0,View.MeasureSpec.UNSPECIFIED));
            heights[i]=child.getMeasuredHeight();
            groupHeight(child,from,heights[i],false);
        }
        float to=run.folded?0f:1f;
        ValueAnimator animator=ValueAnimator.ofFloat(from,to);
        animator.setDuration(200);animator.setInterpolator(new android.view.animation.DecelerateInterpolator());
        animator.addUpdateListener(frame -> {
            float value=(Float)frame.getAnimatedValue();
            for(int i=0;i<children.size();i++)groupHeight(children.get(i),value,heights[i],false);
        });
        animator.addListener(new AnimatorListenerAdapter(){
            @Override public void onAnimationEnd(Animator done){
                if(groupAnimations.get(run.id)!=done)return;
                groupAnimations.remove(run.id);
                for(LinearLayout child:children)groupHeight(child,to,0,true);
            }
        });
        groupAnimations.put(run.id,animator);animator.start();
    }

    private void renderMessages() {
        if (messageViews.isEmpty()) messages.removeAllViews();
        if (rows.isEmpty()) { TextView empty = label("Chưa có tin nhắn trong phiên này.", 14, 0xffbba792); messages.addView(empty); return; }
        int index=0;
        // Materialize the same runs as display::grouped, across page boundaries.
        // Keep every child keyed by its real history position for live updates.
        TreeMap<Long,ToolRun> runs=toolRuns();
        reconcileHeaders(runs);
        ToolRun current=null;
        for (java.util.Map.Entry<Long,JSONObject> entry : rows.entrySet()) {
            JSONObject row=entry.getValue();
            if (runs.containsKey(entry.getKey())) {
                current=runs.get(entry.getKey());
                renderGroup(current,index++);
            } else if (current!=null && entry.getKey()>current.last) current=null;
            String author = row.optString("who", "Claudex");
            String body = row.optString("text", "");
            JSONObject communication = row.optJSONObject("communication");
            // Match Slint: user messages and received peer messages align right.
            boolean rightSide = communication == null
                    ? ("Bạn".equals(author) || "user".equals(author))
                    : !"outbound".equals(communication.optString("direction"));
            String actionFacts="";
            if (communication != null) {
                boolean outgoing = "outbound".equals(communication.optString("direction"));
                String peer = communication.optString(outgoing ? "recipient_label" : "sender_label", "");
                if (peer.isEmpty() || peer.startsWith("/root")) peer = "Agent";
                String delivery=communication.optString("status");
                author = (outgoing ? "Gửi đến " : "Nhận từ ")+peer;
                if (outgoing) actionFacts="failed".equals(delivery)?"Gửi lỗi":
                        "unconfirmed".equals(delivery)?"Chưa xác nhận":"";
            }
            String tool = row.optString("tool");
            if (!tool.isEmpty()) {
                String state=row.optString("status"), elapsed=row.optString("elapsed_label");
                String result="running".equals(state)?"Đang chạy":"failed".equals(state)?"Lỗi":
                        "ok".equals(state)?"Xong":"cancelled".equals(state)?"Đã hủy":"";
                actionFacts=result+(elapsed.isEmpty()?"":(result.isEmpty()?"":" · ")+elapsed.replace(' ','\u00a0'));
                author=body;
                body=row.optString("summary");
            } else if (body.isEmpty()) body = row.optString("media_label", "");
            boolean collapsible=(communication!=null || !tool.isEmpty()) && !body.isEmpty();
            LinearLayout card=messageViews.get(entry.getKey());
            boolean bodyChanged = card == null;
            if(card==null) {
                card=new MessageCard();card.setOrientation(LinearLayout.VERTICAL);card.setPadding(dp(10),dp(8),dp(10),dp(8));
                LinearLayout header=new LinearLayout(this);header.setGravity(Gravity.CENTER_VERTICAL);header.setMinimumHeight(dp(48));
                LinearLayout caption=new LinearLayout(this);caption.setOrientation(LinearLayout.VERTICAL);
                TextView who=label(author,13,0xffcbb198);who.setTypeface(null,Typeface.BOLD);
                caption.addView(who,new LinearLayout.LayoutParams(-1,-2));
                caption.addView(label("",12,0xffbca790),new LinearLayout.LayoutParams(-1,-2));
                header.addView(caption,new LinearLayout.LayoutParams(0,-2,1));
                Button fold=new Disclosure();
                header.addView(fold,new LinearLayout.LayoutParams(dp(48),dp(48)));card.addView(header);
                TextView text=label(body,15,0xfff5e9dc);text.setTextIsSelectable(true);card.addView(text);
                LinearLayout.LayoutParams spacing=new LinearLayout.LayoutParams(-2,-2);spacing.bottomMargin=dp(8);
                messages.addView(card,index,spacing);messageViews.put(entry.getKey(),card);
            } else {
                LinearLayout caption=(LinearLayout)((LinearLayout)card.getChildAt(0)).getChildAt(0);
                TextView who=(TextView)caption.getChildAt(0),text=(TextView)card.getChildAt(1);
                if(!who.getText().toString().equals(author))who.setText(author);
                if(!text.getText().toString().equals(body)){text.setText(body);bodyChanged=true;}
            }
            index++;
            if (current==null || !groupAnimations.containsKey(current.id)) {
                int visibility=current!=null && current.folded?View.GONE:View.VISIBLE;
                if(card.getVisibility()!=visibility)card.setVisibility(visibility);
            }
            if (!bodyChanged && card.getTag()==row) continue;
            card.setTag(row);
            bindMedia(entry.getKey(), row, card);
            card.setBackground(messageSurface(rightSide,communication!=null));
            LinearLayout.LayoutParams placement=(LinearLayout.LayoutParams)card.getLayoutParams();
            placement.gravity=rightSide?Gravity.RIGHT:Gravity.LEFT;
            placement.leftMargin=rightSide?dp(16):0;
            placement.rightMargin=rightSide?0:dp(16);
            card.setLayoutParams(placement);
            LinearLayout header=(LinearLayout)card.getChildAt(0);
            LinearLayout caption=(LinearLayout)header.getChildAt(0);
            bindPeerLink((TextView)caption.getChildAt(0), communication, author);
            TextView facts=(TextView)caption.getChildAt(1);
            facts.setVisibility(actionFacts.isEmpty()?View.GONE:View.VISIBLE);
            facts.setText(actionFacts);
            facts.setTextColor("failed".equals(row.optString("status")) || "Gửi lỗi".equals(actionFacts)?0xffffa08a:0xffbca790);
            header.setMinimumHeight(collapsible?dp(48):dp(22));
            TextView text=(TextView)card.getChildAt(1);
            Button toggle=(Button)header.getChildAt(1);
            toggle.setVisibility(collapsible?View.VISIBLE:View.GONE);
            if (collapsible) bindFold(entry.getKey(),text,toggle,bodyChanged);
            else {
                ValueAnimator old=foldAnimations.remove(entry.getKey());if(old!=null)old.cancel();
                toggle.setOnClickListener(null);
                settleFold(text,false);
                if (body.isEmpty()) text.setVisibility(View.GONE);
            }
        }
        scheduleMedia();
    }

    private final class MediaTile extends android.widget.FrameLayout {
        final long position;
        final int index, ticket;
        final JSONObject row;
        final String source, expectedOwner;
        final android.widget.ImageView picture;
        android.graphics.Bitmap bitmap;
        boolean failed;
        volatile boolean active=true, mediaVisible;
        MediaTile(long position, int index, JSONObject row) {
            super(NativeBubbleChatActivity.this);
            this.position=position; this.index=index; this.row=row;
            ticket=generation; source=session; expectedOwner=owner;
            setBackground(surface(0xff40342a,12)); setClipToOutline(true);
            TextView placeholder=label("Ảnh "+(index+1),13,0xffcbb198);
            placeholder.setGravity(Gravity.CENTER);
            addView(placeholder,new android.widget.FrameLayout.LayoutParams(-1,-1));
            picture=new android.widget.ImageView(NativeBubbleChatActivity.this);
            picture.setScaleType(android.widget.ImageView.ScaleType.CENTER_CROP);
            picture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            addView(picture,new android.widget.FrameLayout.LayoutParams(-1,-1));
            setContentDescription("Mở ảnh "+(index+1)+"; chạm hai lần để phóng to trong trình xem");
            setFocusable(true); setClickable(true);
            setOnClickListener(v -> { if (currentTile(this)) openImage(this); });
        }
        void release() {
            if(bitmap==null)return;
            picture.animate().cancel(); picture.setImageDrawable(null);
            if(bitmap!=null && !bitmap.isRecycled())bitmap.recycle();
            bitmap=null;
        }
    }

    private final class MediaGallery extends android.view.ViewGroup {
        private int columns=1,edge;
        MediaGallery(){super(NativeBubbleChatActivity.this);}
        @Override protected void onMeasure(int widthSpec,int heightSpec) {
            int available=View.MeasureSpec.getMode(widthSpec)==View.MeasureSpec.UNSPECIFIED
                    ?dp(214):View.MeasureSpec.getSize(widthSpec);
            int width=Math.max(1,Math.min(available,dp(getChildCount()>1?214:104)));
            columns=getChildCount()>1 && width>=dp(214)?2:1;
            edge=Math.max(1,Math.min(dp(104),(width-(columns-1)*dp(6))/columns));
            int exact=View.MeasureSpec.makeMeasureSpec(edge,View.MeasureSpec.EXACTLY);
            for(int i=0;i<getChildCount();i++)getChildAt(i).measure(exact,exact);
            int lines=(getChildCount()+columns-1)/columns;
            setMeasuredDimension(edge*columns+dp(6)*(columns-1),lines*edge+dp(6)*Math.max(0,lines-1));
        }
        @Override protected void onLayout(boolean changed,int l,int t,int r,int b) {
            for(int i=0;i<getChildCount();i++) {
                int x=(i%columns)*(edge+dp(6)),y=(i/columns)*(edge+dp(6));
                getChildAt(i).layout(x,y,x+edge,y+edge);
            }
            // Schedule after this traversal: the first visibility query must
            // see laid-out cards, not zero rectangles in the pre-draw frame.
            scheduleMedia();
        }
    }

    private void bindMedia(long position, JSONObject row, LinearLayout card) {
        ArrayList<MediaTile> previous=mediaTiles.remove(position);
        if(previous!=null && previous.contains(viewedTile))dismissImage();
        if(previous!=null)for(MediaTile tile:previous){tile.active=false;tile.mediaVisible=false;tile.release();}
        // Header and text keep their established indices for folding/anchors.
        while(card.getChildCount()>2)card.removeViewAt(2);
        int count=Math.max(0,Math.min(256,row.optInt("images",0)));
        if(count==0)return;
        MediaGallery gallery=new MediaGallery();
        ArrayList<MediaTile> tiles=new ArrayList<>();
        // Reserve measured square geometry before decode. Narrow embedded
        // tasks use one column rather than clipping a fixed two-column grid.
        for(int index=0;index<count;index++) {
            MediaTile tile=new MediaTile(position,index,row);tiles.add(tile);
            gallery.addView(tile,new android.view.ViewGroup.LayoutParams(-2,-2));
        }
        LinearLayout.LayoutParams gallerySize=new LinearLayout.LayoutParams(-2,-2);gallerySize.topMargin=dp(6);
        card.addView(gallery,gallerySize);mediaTiles.put(position,tiles);
    }

    private boolean currentTile(MediaTile tile) {
        LinearLayout card=messageViews.get(tile.position);
        ArrayList<MediaTile> current=mediaTiles.get(tile.position);
        return same(tile.ticket,tile.source,tile.expectedOwner) && rows.get(tile.position)==tile.row
                && card!=null && card.getTag()==tile.row && current!=null && current.contains(tile);
    }

    private boolean visibleTile(MediaTile tile) {
        if(!resumed || !tile.isShown() || scroll==null)return false;
        android.graphics.Rect visible=new android.graphics.Rect(),viewport=new android.graphics.Rect();
        return tile.getGlobalVisibleRect(visible) && scroll.getGlobalVisibleRect(viewport)
                && visible.intersect(viewport) && !visible.isEmpty();
    }

    private boolean mediaScheduled;
    private final Runnable mediaFrame=() -> {mediaScheduled=false;loadVisibleMedia();};
    private void scheduleMedia() {
        if(scroll!=null && !closed && !mediaScheduled) {
            mediaScheduled=true;
            // Handler dispatch runs after the current measure/layout traversal.
            main.post(mediaFrame);
        }
    }

    private final class MediaLoad {
        final MediaTile tile;
        final boolean full;
        final long revision=mediaRevision;
        final int physicalEdge;
        volatile boolean cancelled;
        MediaLoad(MediaTile tile,boolean full){this.tile=tile;this.full=full;physicalEdge=dp(104);}
        boolean live(){return !cancelled && revision==mediaRevision && tile.ticket==generation && tile.active
                && (full || tile.mediaVisible) && app().acceptsNoticeOwner(tile.expectedOwner);}
        void check(){if(!live())throw new java.util.concurrent.CancellationException();}
    }

    private String resolveImage(MediaLoad load) throws Exception {
        load.check();MediaTile tile=load.tile;
        String key=app().nativeSavedPeer();
        if(key==null || !tile.expectedOwner.equals(ClaudexApplication.peerOwner(key)))throw new SecurityException();
        System.loadLibrary("claudex_native_ui");
        String path=imagePath(app(),key,tile.source,tile.position,tile.index);
        load.check();
        return path;
    }

    private android.graphics.Bitmap decodedImage(MediaLoad load) throws Exception {
        load.check();String path=resolveImage(load);load.check();
        if(path==null)return null;
        java.io.File file=new java.io.File(path).getCanonicalFile();
        String cache=new java.io.File(app().getFilesDir(),"media-cache").getCanonicalPath()+java.io.File.separator;
        if(!file.getPath().startsWith(cache) || !file.isFile() || file.length()>8L*1024*1024)return null;
        if(load.full) {
            android.graphics.BitmapFactory.Options bounds=new android.graphics.BitmapFactory.Options();
            bounds.inJustDecodeBounds=true;android.graphics.BitmapFactory.decodeFile(file.getPath(),bounds);
            if(bounds.outWidth<=0 || bounds.outHeight<=0 || bounds.outWidth>16384 || bounds.outHeight>16384)return null;
            int sample=1;
            while(Math.max(bounds.outWidth/sample,bounds.outHeight/sample)>4096 && sample<32)sample*=2;
            if((long)((bounds.outWidth+sample-1)/sample)*((bounds.outHeight+sample-1)/sample)>8L*1024*1024)return null;
        }
        // Existing helpers accept app-private paths only, bound allocation and
        // crop thumbnails before resize; no external URI/file intent is used.
        load.check();
        byte[] png=load.full?app().mediaThumbnail(file.getPath(),false,2048):app().mediaTileThumbnail(file.getPath(),false,Math.min(768,load.physicalEdge));
        load.check();
        if(png==null)return null;
        return android.graphics.BitmapFactory.decodeByteArray(png,0,png.length);
    }

    private void loadVisibleMedia() {
        if(closed || !owned()) { dismissImage();return; }
        MediaTile next=null;
        for(ArrayList<MediaTile> tiles:mediaTiles.values())for(MediaTile tile:tiles) {
            tile.mediaVisible=currentTile(tile) && visibleTile(tile);
            if(!tile.mediaVisible) {
                tile.release();
            } else if(next==null && tile.bitmap==null && !tile.failed)next=tile;
        }
        if(next==null || mediaBusy || !resumed || imageDialog!=null)return;
        final MediaTile tile=next;
        final MediaLoad load=new MediaLoad(tile,false);
        final long request=++mediaRequest;mediaBusy=true;
        try { mediaIo.execute(() -> {
            android.graphics.Bitmap decoded=null;
            try { decoded=decodedImage(load); }
            catch(Exception | LinkageError | OutOfMemoryError unavailable) { }
            final android.graphics.Bitmap result=decoded;
            main.post(() -> {
                if(request==mediaRequest)mediaBusy=false;
                if(request!=mediaRequest || !load.live() || !currentTile(tile) || !visibleTile(tile)) {
                    if(result!=null)result.recycle();
                } else if(result==null) {
                    tile.failed=true;tile.setContentDescription("Ảnh "+(tile.index+1)+" chưa tải được; chạm để thử mở");
                } else {
                    tile.bitmap=result;tile.picture.setAlpha(0f);tile.picture.setImageBitmap(result);
                    tile.picture.animate().alpha(1f).setDuration(140).start();
                }
                scheduleMedia();
            });
        }); } catch(java.util.concurrent.RejectedExecutionException unavailable) { mediaBusy=false; }
    }

    private void openImage(MediaTile tile) {
        if(!currentTile(tile) || !resumed)return;
        dismissImage();
        final android.app.Dialog dialog=new android.app.Dialog(this,android.R.style.Theme_Material_NoActionBar) {
            @Override public void onBackPressed() { closeImage(this); }
        };
        imageDialog=dialog;
        viewedTile=tile;
        final MediaLoad load=new MediaLoad(tile,true);viewerLoad=load;
        android.widget.FrameLayout panel=new android.widget.FrameLayout(this);
        panel.setBackgroundColor(0xff181310);panel.setFitsSystemWindows(true);
        final ZoomImage zoom=new ZoomImage();imageViewer=zoom;
        zoom.setContentDescription("Ảnh "+(tile.index+1)+". Chụm để thu phóng, kéo để di chuyển, chạm hai lần để phóng to hoặc đặt lại.");
        panel.addView(zoom,new android.widget.FrameLayout.LayoutParams(-1,-1));
        final TextView state=label("Đang mở ảnh…",15,0xffead7bf);state.setGravity(Gravity.CENTER);
        state.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        panel.addView(state,new android.widget.FrameLayout.LayoutParams(-1,-1));
        Button close=button("Đóng","Đóng ảnh, trở lại đúng vị trí cuộc trò chuyện");
        android.widget.FrameLayout.LayoutParams closeSize=new android.widget.FrameLayout.LayoutParams(dp(80),dp(48),Gravity.TOP|Gravity.RIGHT);
        closeSize.setMargins(dp(12),dp(12),dp(12),dp(12));panel.addView(close,closeSize);
        close.setOnClickListener(v -> closeImage(dialog));
        Button magnify=button("Thu/phóng","Phóng to ảnh hoặc đặt lại kích thước");
        android.widget.FrameLayout.LayoutParams zoomSize=new android.widget.FrameLayout.LayoutParams(dp(120),dp(48),Gravity.BOTTOM|Gravity.CENTER_HORIZONTAL);
        zoomSize.bottomMargin=dp(16);panel.addView(magnify,zoomSize);
        magnify.setEnabled(false);magnify.setOnClickListener(v -> zoom.toggle(zoom.getWidth()/2f,zoom.getHeight()/2f));
        dialog.setContentView(panel);
        dialog.setOnDismissListener(d -> {
            load.cancelled=true;if(viewerLoad==load)viewerLoad=null;
            zoom.release();
            if(imageDialog==dialog){imageDialog=null;imageViewer=null;viewedTile=null;scheduleMedia();}
        });
        dialog.show();dialog.getWindow().setLayout(-1,-1);
        panel.setAlpha(0f);panel.animate().alpha(1f).setDuration(160).start();
        try { mediaIo.execute(() -> {
            android.graphics.Bitmap decoded=null;
            try { decoded=decodedImage(load); }
            catch(Exception | LinkageError | OutOfMemoryError unavailable) { }
            final android.graphics.Bitmap result=decoded;
            main.post(() -> {
                if(!load.live() || imageDialog!=dialog || !dialog.isShowing() || !currentTile(tile) || !resumed) {
                    if(result!=null)result.recycle();if(imageDialog==dialog)dismissImage();return;
                }
                if(result==null)state.setText("Không tải được ảnh. Đóng và chạm lại để thử.");
                else {zoom.setBitmap(result);state.setVisibility(View.GONE);magnify.setEnabled(true);}
            });
        }); } catch(java.util.concurrent.RejectedExecutionException unavailable) {state.setText("Ảnh đang bận. Đóng và thử lại.");}
    }

    private void closeImage(android.app.Dialog dialog) {
        if(dialog!=imageDialog || !dialog.isShowing())return;
        if(viewerLoad!=null)viewerLoad.cancelled=true;
        View decor=dialog.getWindow().getDecorView();
        decor.animate().cancel();decor.animate().alpha(0f).setDuration(140).withEndAction(dialog::dismiss).start();
    }

    private void dismissImage() {
        if(viewerLoad!=null)viewerLoad.cancelled=true;viewerLoad=null;
        android.app.Dialog dialog=imageDialog;imageDialog=null;
        viewedTile=null;
        if(imageViewer!=null)imageViewer.release();imageViewer=null;
        if(dialog!=null){dialog.getWindow().getDecorView().animate().cancel();dialog.dismiss();}
    }

    private void clearMedia() {
        mediaRevision++;mediaRequest++;mediaBusy=false;mediaIo.getQueue().clear();main.removeCallbacks(mediaFrame);mediaScheduled=false;
        dismissImage();
        for(ArrayList<MediaTile> tiles:mediaTiles.values())for(MediaTile tile:tiles){tile.active=false;tile.mediaVisible=false;tile.release();}
        mediaTiles.clear();
    }

    /** Matrix-based native viewer. Source is bounded to 2048px by the shared
     * decoder; gestures never allocate new bitmaps or disturb the chat anchor. */
    private final class ZoomImage extends View {
        private android.graphics.Bitmap bitmap;
        private final android.graphics.Paint paint=new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG|android.graphics.Paint.FILTER_BITMAP_FLAG);
        private final android.graphics.Matrix matrix=new android.graphics.Matrix();
        private final android.view.ScaleGestureDetector pinch;
        private final android.view.GestureDetector gestures;
        private float zoom=1f,offsetX,offsetY;
        private ValueAnimator animation;
        ZoomImage() {
            super(NativeBubbleChatActivity.this);setFocusable(true);
            pinch=new android.view.ScaleGestureDetector(getContext(),new android.view.ScaleGestureDetector.SimpleOnScaleGestureListener(){
                @Override public boolean onScaleBegin(android.view.ScaleGestureDetector detector){stopAnimation();return bitmap!=null;}
                @Override public boolean onScale(android.view.ScaleGestureDetector detector){
                    scaleTo(zoom*detector.getScaleFactor(),detector.getFocusX(),detector.getFocusY());return true;
                }
            });
            pinch.setQuickScaleEnabled(false);
            gestures=new android.view.GestureDetector(getContext(),new android.view.GestureDetector.SimpleOnGestureListener(){
                @Override public boolean onDown(android.view.MotionEvent e){return true;}
                @Override public boolean onScroll(android.view.MotionEvent a,android.view.MotionEvent b,float dx,float dy){
                    if(!pinch.isInProgress()){offsetX-=dx;offsetY-=dy;constrain();invalidate();}return true;
                }
                @Override public boolean onDoubleTap(android.view.MotionEvent e){toggle(e.getX(),e.getY());return true;}
                @Override public boolean onSingleTapConfirmed(android.view.MotionEvent e){performClick();return true;}
            });
        }
        @Override public boolean performClick(){super.performClick();return true;}
        void setBitmap(android.graphics.Bitmap value){release();bitmap=value;zoom=1;offsetX=offsetY=0;invalidate();}
        void stopAnimation(){if(animation!=null){animation.cancel();animation=null;}}
        void release(){stopAnimation();if(bitmap!=null && !bitmap.isRecycled())bitmap.recycle();bitmap=null;invalidate();}
        private float fit(){return bitmap==null?1f:Math.min(getWidth()/(float)bitmap.getWidth(),getHeight()/(float)bitmap.getHeight());}
        private void constrain(){
            if(bitmap==null)return;
            float s=fit()*zoom;
            float mx=Math.max(0,(bitmap.getWidth()*s-getWidth())/2f),my=Math.max(0,(bitmap.getHeight()*s-getHeight())/2f);
            offsetX=Math.max(-mx,Math.min(mx,offsetX));offsetY=Math.max(-my,Math.min(my,offsetY));
        }
        private void scaleTo(float next,float x,float y){
            next=Math.max(1f,Math.min(5f,next));float ratio=next/zoom;
            offsetX=(offsetX-(x-getWidth()/2f))*ratio+(x-getWidth()/2f);
            offsetY=(offsetY-(y-getHeight()/2f))*ratio+(y-getHeight()/2f);
            zoom=next;constrain();invalidate();
        }
        void toggle(float x,float y){
            if(bitmap==null)return;stopAnimation();float from=zoom,to=zoom>1.1f?1f:2.5f;
            animation=ValueAnimator.ofFloat(from,to);animation.setDuration(180);
            animation.setInterpolator(new android.view.animation.DecelerateInterpolator());
            animation.addUpdateListener(value -> scaleTo((Float)value.getAnimatedValue(),x,y));animation.start();
        }
        @Override protected void onSizeChanged(int w,int h,int ow,int oh){super.onSizeChanged(w,h,ow,oh);constrain();}
        @Override protected void onDraw(android.graphics.Canvas canvas){
            super.onDraw(canvas);if(bitmap==null || bitmap.isRecycled())return;
            float s=fit()*zoom;matrix.reset();matrix.postScale(s,s);
            matrix.postTranslate((getWidth()-bitmap.getWidth()*s)/2f+offsetX,(getHeight()-bitmap.getHeight()*s)/2f+offsetY);
            canvas.drawBitmap(bitmap,matrix,paint);
        }
        @Override public boolean onTouchEvent(android.view.MotionEvent event){
            // Cancel the previous transition before GestureDetector dispatches
            // this DOWN; its onDoubleTap may start the replacement transition.
            if(event.getActionMasked()==android.view.MotionEvent.ACTION_DOWN)stopAnimation();
            pinch.onTouchEvent(event);gestures.onTouchEvent(event);return true;
        }
    }

    private void cancelFoldAnimations() {
        ArrayList<ValueAnimator> running=new ArrayList<>(foldAnimations.values());
        running.addAll(groupAnimations.values());
        groupAnimations.clear();
        foldAnimations.clear();
        for(ValueAnimator animation:running)animation.cancel();
    }

    private final class Disclosure extends Button {
        private final android.graphics.Paint paint=new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
        private final android.graphics.Path triangle=new android.graphics.Path();
        Disclosure() {
            super(NativeBubbleChatActivity.this);
            setMinWidth(0);setMinHeight(0);setPadding(0,0,0,0);
            setBackground(surface(0x003b3027,12));
            paint.setColor(0xffe3bd97);
            paint.setStrokeJoin(android.graphics.Paint.Join.ROUND);
            paint.setStyle(android.graphics.Paint.Style.FILL_AND_STROKE);
            paint.setStrokeWidth(dp(1));
            triangle.moveTo(-dp(3),-dp(5));triangle.lineTo(dp(4),0);
            triangle.lineTo(-dp(3),dp(5));triangle.close();
        }
        @Override protected void onDraw(android.graphics.Canvas canvas) {
            canvas.save();canvas.translate(getWidth()/2f,getHeight()/2f);
            canvas.drawPath(triangle,paint);canvas.restore();
        }
    }

    private void foldLabel(Button toggle, boolean folded, boolean animate) {
        float angle=folded?0f:90f;
        toggle.animate().cancel();
        if (animate) toggle.animate().rotation(angle).setDuration(180).start();
        else toggle.setRotation(angle);
        toggle.setContentDescription(folded ? "Mở chi tiết" : "Thu gọn chi tiết");
    }

    private void settleFold(TextView text, boolean folded) {
        text.setVisibility(folded?View.GONE:View.VISIBLE);
        text.setMaxLines(Integer.MAX_VALUE);
        text.setEllipsize(null);
        android.view.ViewGroup.LayoutParams layout=text.getLayoutParams();
        layout.height=android.view.ViewGroup.LayoutParams.WRAP_CONTENT;text.setLayoutParams(layout);
    }

    private void bindFold(long position, TextView text, Button toggle, boolean bodyChanged) {
        final String key=scope+"fold:"+position,source=session,expectedOwner=owner;
        final int ticket=generation;
        boolean folded=journal.getBoolean(key,true);
        foldLabel(toggle,folded,false);
        if(bodyChanged || !foldAnimations.containsKey(position)){
            ValueAnimator old=foldAnimations.remove(position);if(old!=null)old.cancel();
            settleFold(text,folded);
        }
        toggle.setOnClickListener(view -> {
            if(!same(ticket,source,expectedOwner))return;
            initialQuestionFocus=false;
            boolean next=!journal.getBoolean(key,true);
            journal.edit().putBoolean(key,next).apply();foldLabel(toggle,next,true);
            ValueAnimator old=foldAnimations.remove(position);if(old!=null)old.cancel();
            int start=text.getVisibility()==View.GONE?0:text.getHeight();
            int width=((View)text.getParent()).getWidth()-dp(20);
            text.setVisibility(View.VISIBLE);
            if(width<=0){settleFold(text,next);return;}
            // Measure the destination but animate this same selectable TextView.
            // A second tap starts from the current height, including mid-close.
            text.measure(View.MeasureSpec.makeMeasureSpec(width,View.MeasureSpec.EXACTLY),View.MeasureSpec.makeMeasureSpec(0,View.MeasureSpec.UNSPECIFIED));
            int end=next?0:text.getMeasuredHeight();
            ValueAnimator animation=ValueAnimator.ofInt(start,end);
            animation.setDuration(180);animation.setInterpolator(new android.view.animation.DecelerateInterpolator());
            animation.addUpdateListener(frame -> {
                if(!same(ticket,source,expectedOwner))return;
                android.view.ViewGroup.LayoutParams layout=text.getLayoutParams();
                layout.height=(Integer)frame.getAnimatedValue();text.setLayoutParams(layout);
            });
            animation.addListener(new AnimatorListenerAdapter(){
                @Override public void onAnimationEnd(Animator done){
                    if(foldAnimations.get(position)!=done)return;
                    foldAnimations.remove(position);
                    if(same(ticket,source,expectedOwner))settleFold(text,next);
                }
            });
            foldAnimations.put(position,animation);animation.start();
        });
    }

    private void bindPeerLink(TextView label, JSONObject communication, String author) {
        // Only the paired host can resolve an agent path within its conversation
        // family. Never guess a chat from a display name or a raw /root path.
        String direction = communication == null ? "" : communication.optString("direction");
        String field = "outbound".equals(direction) ? "recipient_thread_id"
                : "inbound".equals(direction) ? "sender_thread_id" : null;
        final String peer = field == null ? null : canonicalSession(communication.optString(field));
        final String source = session, expectedOwner = owner;
        final int ticket = generation;
        boolean linked = peer != null && !peer.equals(source);
        label.setOnClickListener(null);
        label.setClickable(linked);
        label.setFocusable(linked);
        label.setTextColor("inbound".equals(direction)?0xff9edcc1:linked ? 0xffffbb77 : 0xffcbb198);
        label.setBackground(linked ? surface(0x003b3027, 8) : null);
        label.setMinHeight(linked ? dp(48) : 0);
        label.setGravity(Gravity.CENTER_VERTICAL);
        label.setContentDescription(linked ? author + ". Mở cuộc trò chuyện" : author);
        if (!linked) return;
        label.setOnClickListener(view -> {
            if (!same(ticket, source, expectedOwner)) return;
            saveDraft();
            saveTimeline();
            try {
                // Use the same private, owner-checked mailbox as notifications.
                // NEW_TASK targets the main app task, keeping this bubble's
                // conversation, draft and send destination unchanged.
                Intent open = new Intent(this, com.riseon.cockdex.rust.NativeNotificationClickActivity.class)
                        .setAction(Intent.ACTION_VIEW)
                        .setData(android.net.Uri.parse("cockdex://notice/peer/" + peer))
                        .putExtra("noticeThread", "feed:" + peer)
                        .putExtra("noticeOwner", expectedOwner)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                startActivity(open);
            } catch (android.content.ActivityNotFoundException | SecurityException unavailable) {
                status.setText("Chưa mở được cuộc trò chuyện. Bong bóng vẫn giữ nguyên phiên.");
            }
        });
    }

    private TextView label(String text, int size, int color) {
        TextView view = new TextView(this); view.setText(text); view.setTextSize(size); view.setTextColor(color); return view;
    }

    private void refreshQuestions() {
        if (closed || !owned() || readingQuestions || answering) return;
        readingQuestions = true;
        final String target = session, expectedOwner = owner;
        final int ticket = generation;
        io.execute(() -> {
            JSONObject reply = null;
            try {
                reply = rpc(new JSONObject().put("action", "questions").put("thread", target), expectedOwner);
                if (reply.optJSONArray("requests") == null) throw new IllegalStateException();
            } catch (Exception | LinkageError unavailable) { reply = null; }
            final JSONObject result = reply;
            main.post(() -> {
                if (!same(ticket, target, expectedOwner)) return;
                readingQuestions = false;
                if (result == null) return;
                String pending = journal.getString(scope + "question", "");
                if (!pending.isEmpty()) {
                    boolean exists = false, accepted = false;
                    JSONArray current = result.optJSONArray("requests");
                    for (int i=0;i<current.length();i++) {
                        JSONObject row=current.optJSONObject(i);
                        if(row!=null && pending.equals(row.optString("signature"))) {exists=true;accepted="accepted".equals(row.optString("delivery"));}
                    }
                    if(!exists || accepted)journal.edit().remove(scope+"question").commit();
                }
                String fingerprint = result.optJSONArray("requests").toString() + result.optBoolean("has_other_pending");
                if (fingerprint.equals(questionFingerprint)) return;
                questionFingerprint = fingerprint;
                if (!initialQuestionFocus) anchorTimeline(false);
                renderQuestions(result);
                if(initialQuestionFocus) {
                    if(questionCards.getChildCount()>0)beforeFrame(() -> {
                        if(!initialQuestionFocus)return;
                        moveTo(0);
                        questionCards.setFocusableInTouchMode(true);
                        questionCards.requestFocus();
                    });
                    else { initialQuestionFocus=false; }
                }
            });
        });
    }

    private final class AnswerInput {
        String id;
        boolean multiple;
        RadioGroup radios;
        ArrayList<CheckBox> checks = new ArrayList<>();
        ArrayList<String> options = new ArrayList<>();
        CheckBox useOther;
        EditText text;
        JSONArray values() {
            JSONArray values = new JSONArray();
            if (text != null && (useOther == null || useOther.isChecked())) {
                String value = text.getText().toString();
                if (!value.trim().isEmpty() && value.indexOf('\0') < 0 && value.codePointCount(0,value.length()) <= 32000) values.put(value);
                return values;
            }
            if (radios != null) {
                int selected = radios.getCheckedRadioButtonId();
                for (int i = 0; i < radios.getChildCount(); i++)
                    if (radios.getChildAt(i).getId() == selected) values.put(options.get(i));
            } else for (int i = 0; i < checks.size(); i++) if (checks.get(i).isChecked()) values.put(options.get(i));
            return values;
        }
    }

    private JSONObject response(ArrayList<AnswerInput> inputs) {
        try {
            JSONObject answers = new JSONObject();
            for (AnswerInput input : inputs) {
                JSONArray values = input.values();
                if (values.length() == 0 || (!input.multiple && values.length() != 1)) return null;
                answers.put(input.id, new JSONObject().put("answers", values));
            }
            JSONObject result = new JSONObject().put("answers", answers);
            return result.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8).length <= 262144 ? result : null;
        } catch (JSONException invalid) { return null; }
    }

    private void renderQuestions(JSONObject reply) {
        questionCards.removeAllViews();
        JSONArray cards = reply.optJSONArray("requests");
        for (int index = 0; index < Math.min(cards.length(), 16); index++) {
            JSONObject card = cards.optJSONObject(index);
            if (card == null) continue;
            final String signature = card.optString("signature");
            JSONArray questions = card.optJSONArray("questions");
            if (!signature.matches("[a-fA-F0-9]{64}") || questions == null || questions.length() == 0 || questions.length() > 32) continue;
            String delivery = card.isNull("delivery") ? "" : card.optString("delivery");
            boolean allowed = card.optBoolean("can_answer") && delivery.isEmpty()
                    && !signature.equals(journal.getString(scope + "question", ""));
            LinearLayout panel = new LinearLayout(this); panel.setOrientation(LinearLayout.VERTICAL);
            panel.setPadding(dp(12), dp(12), dp(12), dp(12)); panel.setBackground(surface(0xff3b2d21,16));
            ArrayList<AnswerInput> inputs = new ArrayList<>();
            Button submit = button("Trả lời", "Gửi các lựa chọn và câu trả lời cho đúng yêu cầu");
            Runnable changed = () -> submit.setEnabled(allowed && !answering && owned() && response(inputs) != null);
            Set<String> ids = new HashSet<>();
            boolean valid = true;
            for (int q = 0; q < questions.length(); q++) {
                JSONObject spec = questions.optJSONObject(q);
                if (spec == null || spec.optString("id").isEmpty() || !ids.add(spec.optString("id"))) { valid = false; break; }
                AnswerInput input = new AnswerInput(); input.id = spec.optString("id"); input.multiple = spec.optBoolean("multiSelect");
                inputs.add(input);
                String header = spec.optString("header");
                if (!header.isEmpty()) { TextView heading = label(header,12,0xffffbc7c); heading.setPadding(0,dp(6),0,dp(4)); panel.addView(heading); }
                TextView prompt = label(spec.optString("question"),16,0xfff8eee5); prompt.setTypeface(null,Typeface.BOLD); prompt.setTextIsSelectable(true); panel.addView(prompt);
                JSONArray options = spec.optJSONArray("options"), descriptions = spec.optJSONArray("descriptions");
                int choices = options == null ? 0 : options.length();
                if (choices > 100) { valid = false; break; }
                if (choices > 0 && !input.multiple) { input.radios = new RadioGroup(this); panel.addView(input.radios); }
                for (int option = 0; option < choices; option++) {
                    final String value = options.optString(option);
                    if (value.isEmpty()) { valid = false; break; }
                    input.options.add(value);
                    android.widget.CompoundButton choice;
                    if (input.multiple) { CheckBox box = new CheckBox(this); input.checks.add(box); panel.addView(box); choice = box; }
                    else { RadioButton radio = new RadioButton(this); radio.setId(View.generateViewId()); input.radios.addView(radio); choice = radio; }
                    String description = descriptions == null ? "" : descriptions.optString(option);
                    choice.setText(value + (description.isEmpty() ? "" : "\n" + description));
                    choice.setTextColor(0xfff2e2d0); choice.setButtonTintList(ColorStateList.valueOf(0xffffb970)); choice.setMinHeight(dp(48));
                    choice.setEnabled(allowed); choice.setSaveEnabled(false);
                    choice.setOnCheckedChangeListener((button, checked) -> changed.run());
                }
                if (choices == 0 || spec.optBoolean("isOther")) {
                    if (choices > 0) {
                        input.useOther = new CheckBox(this); input.useOther.setText("Câu trả lời khác");
                        input.useOther.setTextColor(0xfff2e2d0); input.useOther.setMinHeight(dp(48)); input.useOther.setButtonTintList(ColorStateList.valueOf(0xffffb970));
                        input.useOther.setEnabled(allowed); input.useOther.setSaveEnabled(false); panel.addView(input.useOther);
                    }
                    input.text = new EditText(this); input.text.setTextColor(0xfff8eee5); input.text.setHintTextColor(0xffb5a18e);
                    input.text.setHint("Nhập câu trả lời"); input.text.setMinLines(1); input.text.setMaxLines(4);
                    input.text.setBackground(surface(0xff40342a,14));
                    input.text.setPadding(dp(12),dp(10),dp(12),dp(10));
                    input.text.setInputType(android.text.InputType.TYPE_CLASS_TEXT | (spec.optBoolean("isSecret") ? android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD : android.text.InputType.TYPE_TEXT_FLAG_MULTI_LINE));
                    input.text.setSaveEnabled(false); input.text.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
                    input.text.setEnabled(allowed && choices == 0); panel.addView(input.text,new LinearLayout.LayoutParams(-1,-2));
                    input.text.addTextChangedListener(new TextWatcher() {
                        public void beforeTextChanged(CharSequence s,int start,int count,int after) { }
                        public void onTextChanged(CharSequence s,int start,int before,int count) { changed.run(); }
                        public void afterTextChanged(Editable value) { }
                    });
                    if (input.useOther != null) input.useOther.setOnCheckedChangeListener((button,checked) -> {
                        input.text.setEnabled(allowed && checked);
                        if (input.radios != null) for(int i=0;i<input.radios.getChildCount();i++)input.radios.getChildAt(i).setEnabled(allowed&&!checked);
                        for(CheckBox choice:input.checks)choice.setEnabled(allowed&&!checked);
                        changed.run();
                    });
                }
            }
            if (!valid) continue;
            if (!allowed) panel.addView(label("accepted".equals(delivery) ? "Đã trả lời" : "uncertain".equals(delivery) || signature.equals(journal.getString(scope+"question","")) ? "Đang chờ xác nhận. Không gửi lại." : "Câu hỏi này cần xử lý trong Codex Desktop.",13,0xffcbb198));
            panel.addView(submit,new LinearLayout.LayoutParams(-1,dp(48)));
            submit.setOnClickListener(view -> {
                JSONObject answer = response(inputs);
                if (answer == null || !allowed || answering) return;
                submit.setEnabled(false); answerOnce(signature,answer);
            });
            changed.run();
            LinearLayout.LayoutParams gap = new LinearLayout.LayoutParams(-1,-2);gap.bottomMargin=dp(10);questionCards.addView(panel,gap);
        }
        if (reply.optBoolean("has_other_pending")) questionCards.addView(label("Có yêu cầu cần xác nhận trực tiếp trong Codex Desktop.",13,0xffffbc7c));
    }

    private void answerOnce(String signature, JSONObject response) {
        if (!owned() || closed || answering) return;
        final String target=session,expectedOwner=owner,storage=scope;
        synchronized(WRITES) {
            if (!journal.getString(storage+"question","").isEmpty()) return;
            // Only identity is journaled. Secret answers/options never enter preferences.
            if(!journal.edit().putString(storage+"question",signature).commit())return;
        }
        answering=true;status.setText("Đang gửi câu trả lời…");
        final int ticket=generation;
        io.execute(() -> {
            boolean accepted=false;
            try {
                JSONObject result=rpc(new JSONObject().put("action","answer").put("thread",target).put("signature",signature).put("response",response),expectedOwner);
                accepted="accepted".equals(result.optString("state"));
                if(accepted)journal.edit().remove(storage+"question").commit();
            } catch(Exception|LinkageError unavailable) { }
            final boolean done=accepted;
            main.post(() -> {
                if(!same(ticket,target,expectedOwner))return;
                answering=false;
                status.setText(done?"Đã nhận câu trả lời.":"Chưa rõ câu trả lời đã nhận chưa. Không gửi lại tự động.");
                questionFingerprint="";refreshQuestions();refresh(false);
            });
        });
    }

    private boolean same(int ticket, String target, String expectedOwner) {
        return !closed && ticket == generation && target.equals(session) && expectedOwner.equals(owner) && owned();
    }

    final void refreshAvatarView(String id) {
        if(!closed && owned() && session.equals(id) && avatarView!=null)
            avatarView.setImageIcon(NativeBubbleBridge.avatarIcon(this,session,title()));
    }

    private void sendOnce() {
        if (!owned() || closed || sending) return;
        final String target = session, expectedOwner = owner, storage = scope;
        final String text = composer.getText().toString();
        if (text.trim().isEmpty() || text.codePointCount(0, text.length()) > 32000 || text.indexOf('\0') >= 0) return;
        synchronized (WRITES) {
            if (SENDING.contains(storage) || !journal.getString(storage + "operation", "").isEmpty()) return;
            SENDING.add(storage);
        }
        sending = true; updateControls(); status.setText("Đang gửi…");
        final int ticket = generation;
        io.execute(() -> {
            String outcome = "preflight_failed";
            try {
                JSONObject state = rpc(new JSONObject().put("action", "state").put("thread", target), expectedOwner);
                String epoch = state.optString("epoch");
                if (epoch.isEmpty() || (!state.isNull("pending") && !state.optString("pending").isEmpty())) throw new IllegalStateException();
                final String operation = UUID.randomUUID().toString();
                synchronized (WRITES) {
                    if (!journal.edit().putString(storage + "operation", operation).putString(storage + "pending_text", text).putString(storage + "draft", text).commit()) throw new IllegalStateException();
                }
                // Persist before the only native send. If process/lifecycle ends,
                // reopen reads its receipt; it cannot produce a second send.
                outcome = "uncertain";
                JSONObject reply = rpc(new JSONObject().put("action", "send").put("thread", target).put("epoch", epoch).put("operation", operation).put("text", text), expectedOwner);
                outcome = settle(storage, operation, reply, expectedOwner);
            } catch (Exception | LinkageError unavailable) { /* Unknown delivery stays reserved. */ }
            finally { synchronized (WRITES) { SENDING.remove(storage); } }
            final String result = outcome;
            main.post(() -> {
                if (!same(ticket, target, expectedOwner)) return;
                sending = false;
                if ("accepted".equals(result)) {
                    restoring = true; composer.setText(""); restoring = false; status.setText("");
                } else if ("rejected".equals(result)) status.setText("Máy tính từ chối tin. Nội dung được giữ để bạn kiểm tra.");
                else if ("preflight_failed".equals(result)) status.setText("Chưa gửi: không xác minh được trạng thái phiên.");
                else status.setText("Chưa rõ tin đã nhận chưa. Chỉ kiểm tra biên nhận, không gửi lại.");
                updateControls(); refresh(false);
            });
        });
    }

    private String settle(String storage, String operation, JSONObject reply, String expectedOwner) {
        if (!app().acceptsNoticeOwner(expectedOwner) || !operation.equals(reply.optString("operation"))) return "uncertain";
        String receipt = reply.optString("receipt");
        if (!"accepted".equals(receipt) && !"rejected".equals(receipt)) return "uncertain";
        synchronized (WRITES) {
            if (!operation.equals(journal.getString(storage + "operation", ""))) return "uncertain";
            if ("accepted".equals(receipt) && storage.equals(scope)) acceptedDraft = journal.getString(storage + "pending_text", "");
            SharedPreferences.Editor update = journal.edit().remove(storage + "operation").remove(storage + "pending_text");
            if ("accepted".equals(receipt)) update.remove(storage + "draft");
            if (!update.commit()) return "uncertain";
        }
        return receipt;
    }

    private void checkReceipt() {
        if (!owned() || closed || sending) return;
        final String operation = journal.getString(scope + "operation", "");
        if (operation.isEmpty()) { updateControls(); return; }
        final String target = session, expectedOwner = owner, storage = scope;
        final int ticket = generation;
        sending = true; updateControls(); status.setText("Đang kiểm tra biên nhận, không gửi lại…");
        io.execute(() -> {
            String outcome = "uncertain";
            try {
                outcome = settle(storage, operation, rpc(new JSONObject().put("action", "receipt").put("thread", target).put("operation", operation), expectedOwner), expectedOwner);
            }
            catch (Exception | LinkageError unavailable) { }
            final String result = outcome;
            main.post(() -> {
                if (!same(ticket, target, expectedOwner)) return;
                sending = false;
                restoring = true; composer.setText(journal.getString(storage + "draft", "")); restoring = false;
                status.setText("accepted".equals(result) ? "Tin đã được nhận." : "rejected".equals(result) ? "Tin bị từ chối. Nội dung vẫn được giữ." : "Chưa có biên nhận xác định. Không gửi lại tự động.");
                updateControls(); refresh(false);
            });
        });
    }

    @Override protected void onResume() { super.onResume(); resumed = true; if(session!=null)refreshAvatarView(session); main.removeCallbacks(tick); main.post(tick); scheduleMedia(); }
    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused && scroll != null) scroll.post(this::acknowledgeVisible);
    }
    @Override protected void onPause() {
        resumed = false; main.removeCallbacks(tick);main.removeCallbacks(mediaFrame);mediaScheduled=false;
        mediaRevision++;mediaRequest++;mediaBusy=false;mediaIo.getQueue().clear();dismissImage();
        for(ArrayList<MediaTile> tiles:mediaTiles.values())for(MediaTile tile:tiles){tile.mediaVisible=false;tile.release();}
        saveDraft(); saveTimeline(); super.onPause();
    }
    @Override public void onBackPressed() { if(imageDialog!=null){closeImage(imageDialog);return;}saveDraft(); super.onBackPressed(); }
    @Override protected void onDestroy() {
        saveDraft(); saveTimeline(); closed = true; generation++; main.removeCallbacks(tick);
        clearMedia();mediaIo.shutdown();
        cancelFoldAnimations();
        NativeBubbleBridge.forgetAvatar(this);
        // Do not interrupt a sent mutation. Its worker finishes the receipt
        // journal even after a bubble collapses or Android recreates the view.
        io.shutdown(); super.onDestroy();
    }
}
