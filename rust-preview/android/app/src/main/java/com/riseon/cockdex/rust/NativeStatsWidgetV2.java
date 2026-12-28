package com.riseon.cockdex.rust;

import com.riseon.cockdex.R;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.view.View;
import android.widget.RemoteViews;
import android.widget.RemoteViewsService;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import org.json.JSONArray;
import org.json.JSONObject;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Locale;

/** Native-only home-screen monitor. It never starts the legacy WebView activity. */
public final class NativeStatsWidgetV2 extends AppWidgetProvider {
  private static final String ACTION_UPDATE = "com.riseon.cockdex.UPDATE_STATS";
  private static final String LEGACY_ACTION_UPDATE = "com.riseon.cockdex.rust.UPDATE_STATS";
  private static final int FLAGS = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
  // Data hints can be deferred by Android. Keep cached session names visible
  // when stale, but withdraw live and pending indicators until the next snapshot.
  private static final long FRESH_MS = 60_000L;
  private static final long EXPIRY_RETRY_MS = 60_000L;
  private static long lastExpiryAttempt = -1L;
  private static String expiryOwner = "";
  private static final java.util.concurrent.atomic.AtomicBoolean expiryJobRunning =
      new java.util.concurrent.atomic.AtomicBoolean();
  private static final android.os.Handler MAIN = new android.os.Handler(android.os.Looper.getMainLooper());
  private static Runnable expiry;
  private static final String TICK = "com.riseon.cockdex.TICK_WIDGET";
  private static boolean ticking;
  private static final String REFRESH = "com.riseon.cockdex.REFRESH_WIDGET";
  private static final java.util.concurrent.atomic.AtomicBoolean fetching =
      new java.util.concurrent.atomic.AtomicBoolean();
  private static final int PERIODIC_JOB = 0x434e33, REFRESH_JOB = 0x434e34, EXPIRY_JOB = 0x434e35;
  private static final java.util.concurrent.ExecutorService SNAPSHOTS =
      java.util.concurrent.Executors.newSingleThreadExecutor();

  private void requestSnapshot(Context context) {
    queueRefresh(context);
  }

  /** Offline builds use the same OS-owned jobs, without loading Firebase. */
  public static void scheduleMaintenance(Context context) {
    Context app = context.getApplicationContext();
    try {
      android.app.job.JobScheduler jobs = app.getSystemService(android.app.job.JobScheduler.class);
      if (jobs == null) return;
      if (!((com.riseon.cockdex.ClaudexApplication)app).widgetInstalled()) {
        jobs.cancel(PERIODIC_JOB);
        jobs.cancel(REFRESH_JOB);
        jobs.cancel(EXPIRY_JOB);
        return;
      }
      if (jobs.getPendingJob(PERIODIC_JOB) == null)
        jobs.schedule(new android.app.job.JobInfo.Builder(PERIODIC_JOB, new ComponentName(app, Maintenance.class))
            .setRequiredNetworkType(android.app.job.JobInfo.NETWORK_TYPE_ANY)
            .setPersisted(true).setPeriodic(15L * 60 * 1000).build());
    } catch (RuntimeException unavailable) {
      android.util.Log.w("ClaudexWidget", "Maintenance scheduling unavailable");
    }
  }

  public static void queueRefresh(Context context) {
    Context app = context.getApplicationContext();
    if (!((com.riseon.cockdex.ClaudexApplication)app).widgetInstalled()) return;
    try {
      android.app.job.JobScheduler jobs = app.getSystemService(android.app.job.JobScheduler.class);
      if (jobs != null && jobs.getPendingJob(REFRESH_JOB) == null)
        jobs.schedule(new android.app.job.JobInfo.Builder(REFRESH_JOB, new ComponentName(app, Maintenance.class))
            .setRequiredNetworkType(android.app.job.JobInfo.NETWORK_TYPE_ANY).setMinimumLatency(0).build());
    } catch (RuntimeException unavailable) {
      android.util.Log.w("ClaudexWidget", "Refresh scheduling unavailable");
    }
  }

  // Unlike push hints, snapshot freshness also advances when values do not
  // change. An OS-owned local job renews it without asking the desktop to wake
  // Firebase. Keep stale indicators withdrawn until a real read succeeds.
  private static synchronized long expiryDelay(String owner, JSONObject snapshot,
      long wallNow, long elapsedNow) {
    if (!owner.equals(expiryOwner)) { expiryOwner = owner; lastExpiryAttempt = -1L; }
    long updated = snapshot == null ? 0L : snapshot.optLong("updated_epoch", 0L) * 1000L;
    long age = wallNow - updated;
    long freshWait = updated > 0L && age >= 0L && age < FRESH_MS ? FRESH_MS - age + 50L : 0L;
    long retryWait = lastExpiryAttempt >= 0L && elapsedNow >= lastExpiryAttempt
        ? Math.max(0L, EXPIRY_RETRY_MS - (elapsedNow - lastExpiryAttempt)) : 0L;
    return Math.max(freshWait, retryWait);
  }

  private static synchronized boolean admitExpiryRefresh(String owner, JSONObject snapshot,
      long wallNow, long elapsedNow) {
    if (owner.isEmpty() || expiryDelay(owner, snapshot, wallNow, elapsedNow) > 0L) return false;
    lastExpiryAttempt = elapsedNow;
    return true;
  }

  private static void scheduleExpiryRefresh(Context context, JSONObject snapshot) {
    com.riseon.cockdex.ClaudexApplication app =
        (com.riseon.cockdex.ClaudexApplication)context.getApplicationContext();
    try {
      android.app.job.JobScheduler jobs = app.getSystemService(android.app.job.JobScheduler.class);
      if (jobs == null) return;
      String owner = app.nativePeerOwner();
      if (!app.widgetInstalled() || owner.isEmpty()) { jobs.cancel(EXPIRY_JOB); return; }
      if (expiryJobRunning.get()) return;
      long delay = expiryDelay(owner, snapshot, System.currentTimeMillis(),
          android.os.SystemClock.elapsedRealtime());
      jobs.schedule(new android.app.job.JobInfo.Builder(EXPIRY_JOB, new ComponentName(app, Maintenance.class))
          .setRequiredNetworkType(android.app.job.JobInfo.NETWORK_TYPE_ANY)
          .setMinimumLatency(Math.max(1L, delay)).build());
    } catch (RuntimeException unavailable) {
      android.util.Log.w("ClaudexWidget", "Freshness refresh scheduling unavailable");
    }
  }

  public static void refreshSnapshotOnce(Context context) {
    com.riseon.cockdex.ClaudexApplication app =
        (com.riseon.cockdex.ClaudexApplication)context.getApplicationContext();
    if (!app.widgetInstalled() || !fetching.compareAndSet(false, true)) return;
    try { com.riseon.cockdex.NoticeService.refreshWidgetOnce(app); }
    finally { fetching.set(false); }
  }

  public static final class Maintenance extends android.app.job.JobService {
    private final java.util.Set<android.app.job.JobParameters> active =
        java.util.concurrent.ConcurrentHashMap.newKeySet();
    @Override public boolean onStartJob(android.app.job.JobParameters parameters) {
      active.add(parameters);
      SNAPSHOTS.execute(() -> {
        try {
          if (!active.contains(parameters)) return;
          if (parameters.getJobId() == EXPIRY_JOB) {
            expiryJobRunning.set(true);
            com.riseon.cockdex.ClaudexApplication app =
                (com.riseon.cockdex.ClaudexApplication)getApplication();
            if (app.widgetInstalled() && admitExpiryRefresh(app.nativePeerOwner(), readSnapshot(this),
                System.currentTimeMillis(), android.os.SystemClock.elapsedRealtime()))
              refreshSnapshotOnce(this);
          } else {
            refreshSnapshotOnce(this);
            if (active.contains(parameters))
              ((com.riseon.cockdex.ClaudexApplication)getApplication()).renewWidgetPush();
          }
        } finally {
          if (parameters.getJobId() == EXPIRY_JOB) expiryJobRunning.set(false);
          if (active.remove(parameters)) {
            jobFinished(parameters, false);
            if (parameters.getJobId() == EXPIRY_JOB)
              scheduleExpiryRefresh(this, readSnapshot(this));
          }
        }
      });
      return true;
    }
    @Override public boolean onStopJob(android.app.job.JobParameters parameters) {
      active.remove(parameters);
      return false;
    }
  }

  @Override public void onEnabled(Context context) {
    ((com.riseon.cockdex.ClaudexApplication)context.getApplicationContext()).maintainWidget();
    queueRefresh(context);
  }

  @Override public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
    ((com.riseon.cockdex.ClaudexApplication)context.getApplicationContext()).maintainWidget();
    publish(context, manager);
    requestSnapshot(context);
  }

  @Override public void onReceive(Context context, Intent intent) {
    if (REFRESH.equals(intent.getAction())) {
      ((com.riseon.cockdex.ClaudexApplication)context.getApplicationContext()).maintainWidget();
      requestSnapshot(context);
      return;
    }
    if (TICK.equals(intent.getAction())) {
      publish(context, AppWidgetManager.getInstance(context));
      return;
    }
    super.onReceive(context, intent);
    if (ACTION_UPDATE.equals(intent.getAction()) || LEGACY_ACTION_UPDATE.equals(intent.getAction())) {
      publish(context, AppWidgetManager.getInstance(context));
    }
  }

  private static PendingIntent tick(Context context) {
    return PendingIntent.getBroadcast(context, 903, new Intent(context, NativeStatsWidgetV2.class).setAction(TICK), FLAGS);
  }

  /** "5 minutes ago" goes on without news. It never wakes the phone: a tick due
   * while it slept comes as it is woken. */
  private static void keepTicking(Context app) {
    if (ticking) return;
    android.app.AlarmManager alarms = app.getSystemService(android.app.AlarmManager.class);
    if (alarms == null) return;
    alarms.setInexactRepeating(android.app.AlarmManager.ELAPSED_REALTIME,
        android.os.SystemClock.elapsedRealtime() + 60_000L, 60_000L, tick(app));
    ticking = true;
  }

  private static void publish(Context context, AppWidgetManager manager) {
    Context app = context.getApplicationContext();
    if (android.os.Looper.myLooper() != MAIN.getLooper()) {
      MAIN.post(() -> publish(app, manager));
      return;
    }
    if (expiry != null) {
      MAIN.removeCallbacks(expiry);
      expiry = null;
    }
    int[] ids = manager.getAppWidgetIds(new ComponentName(context, NativeStatsWidgetV2.class));
    if (ids.length == 0) return;
    keepTicking(app);
    JSONObject snapshot = readSnapshot(context);
    scheduleExpiryRefresh(app, snapshot);
    RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget_monitor);
    Intent open = new Intent().setComponent(new ComponentName(context, "android.app.NativeActivity"));
    open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
    PendingIntent tap = PendingIntent.getActivity(context, 0, open, FLAGS);
    views.setOnClickPendingIntent(R.id.widget_root, tap);
    Intent refresh = new Intent(context, NativeStatsWidgetV2.class).setAction(REFRESH);
    views.setOnClickPendingIntent(R.id.widget_updated, PendingIntent.getBroadcast(context, 902, refresh, FLAGS));
    views.setContentDescription(R.id.widget_updated, "Làm mới số liệu");
    // A launcher retains its RemoteViewsAdapter across APK replacement.
    // Keep its identity stable on data refresh, but never bind to an adapter
    // from a package that has since been replaced or a different process.
    Intent source = new Intent(context, SessionsService.class).setData(
        android.net.Uri.parse("cockdex-widget://sessions/" + PROVIDER_RUN));
    Intent click = new Intent(context, NativeNotificationClickActivity.class)
        .setAction("com.riseon.cockdex.WIDGET_SESSION");
    int flags = PendingIntent.FLAG_UPDATE_CURRENT;
    if (android.os.Build.VERSION.SDK_INT >= 31) flags |= PendingIntent.FLAG_MUTABLE;
    views.setPendingIntentTemplate(R.id.session_scroll, PendingIntent.getActivity(context, 901, click, flags));
    boolean hasSnapshot = false;
    // Codex alone needs no name; with Claude's accounts each has its row.
    JSONObject claude = snapshot == null ? null : snapshot.optJSONObject("claude");
    int named = claude == null ? View.GONE : View.VISIBLE;
    for (int id : new int[] {R.id.widget_corner, R.id.widget_codex_name, R.id.widget_claude_name, R.id.widget_claude})
      views.setViewVisibility(id, named);
    if (snapshot == null || snapshot.has("error")) {
      views.setTextViewText(R.id.widget_five, "—");
      views.setTextViewText(R.id.widget_week, "—");
      views.setTextViewText(R.id.widget_speed, "—");
      views.setTextViewText(R.id.widget_auth, "—");
      views.setTextViewText(R.id.session_empty, "Chưa kết nối");
      views.setTextViewText(R.id.widget_updated, "Chưa có dữ liệu");
    } else {
      views.setTextViewText(R.id.widget_five, metric(snapshot, "reported_hours", "hours", "hours_partial", "%"));
      views.setTextViewText(R.id.widget_week, metric(snapshot, "week", null, "week_partial", "%"));
      views.setTextViewText(R.id.widget_speed, metric(snapshot, "speed", null, "depletion_partial", "%"));
      views.setTextViewText(R.id.widget_auth, metric(snapshot, "auth", null, "auth_partial", ""));
      long updated = snapshot.optLong("updated_epoch", 0L) * 1000L;
      long age = System.currentTimeMillis() - updated;
      boolean fresh = updated > 0 && age >= 0 && age < FRESH_MS;
      hasSnapshot = true;
      // Old values are a reference only. Restore each color explicitly because
      // launchers can reapply the new RemoteViews to the same widget instance.
      int normal = context.getColor(fresh ? R.color.widget_text : R.color.widget_muted);
      views.setTextColor(R.id.widget_five, normal);
      views.setTextColor(R.id.widget_week, normal);
      views.setTextColor(R.id.widget_speed, normal);
      views.setTextColor(R.id.widget_auth, normal);
      if (claude != null) {
        views.setTextViewText(R.id.widget_claude_five, metric(claude, "hours", null, null, "%"));
        views.setTextViewText(R.id.widget_claude_week, metric(claude, "week", null, null, "%"));
        views.setTextViewText(R.id.widget_claude_speed, metric(claude, "speed", null, null, "%"));
        views.setTextViewText(R.id.widget_claude_auth, metric(claude, "auth", null, null, ""));
        for (int id : new int[] {R.id.widget_claude_five, R.id.widget_claude_week, R.id.widget_claude_speed, R.id.widget_claude_auth})
          views.setTextColor(id, normal);
      }
      views.setTextColor(R.id.session_empty, context.getColor(fresh ? R.color.widget_muted : R.color.widget_accent));
      views.setTextViewText(R.id.session_empty, fresh ? "Chưa có phiên" : "Số liệu cũ · Chưa nhận cập nhật");
      String stamp = updated > 0 ? new java.text.SimpleDateFormat(
          fresh ? "HH:mm:ss" : "HH:mm · dd/MM", Locale.getDefault()).format(new java.util.Date(updated)) : "—";
      views.setTextViewText(R.id.widget_updated, (fresh ? "Cập nhật lúc " : "Dữ liệu cũ · ") + stamp);
      if (fresh) {
        expiry = () -> publish(app, manager);
        MAIN.postDelayed(expiry, FRESH_MS - age + 50);
      }
    }
    // Let ListView manage the empty view. Forcing VISIBLE while its adapter
    // has no rows leaves an empty, untappable rectangle on some launchers.
    // A stale update hid the list. RemoteViews.reapply retains that flag.
    // Restore it before binding the empty view, so a genuinely empty adapter
    // still gets the launcher's normal empty-state handling.
    if (hasSnapshot) views.setViewVisibility(R.id.session_scroll, View.VISIBLE);
    views.setEmptyView(R.id.session_scroll, R.id.session_empty);
    views.setRemoteAdapter(R.id.session_scroll, source);
    if (!hasSnapshot) {
      views.setViewVisibility(R.id.session_scroll, View.GONE);
      views.setViewVisibility(R.id.session_empty, View.VISIBLE);
    }
    manager.updateAppWidget(ids, views);
    manager.notifyAppWidgetViewDataChanged(ids, R.id.session_scroll);
    MAIN.removeCallbacksAndMessages(CLOCKS);
    JSONArray running = snapshot == null ? null : snapshot.optJSONArray("active_ids");
    if (hasSnapshot && running != null && running.length() > 0)
      for (long wait : new long[] {1_200L, 5_000L})
        MAIN.postAtTime(() -> startClocks(app, manager, ids), CLOCKS, android.os.SystemClock.uptimeMillis() + wait);
  }

  private static final Object CLOCKS = new Object();

  /** A clock in a row made off screen waits to be told that it is seen. Both
   * changes reach the launcher as one, so nothing blinks. */
  private static void startClocks(Context app, AppWidgetManager manager, int[] ids) {
    RemoteViews views = new RemoteViews(app.getPackageName(), R.layout.widget_monitor);
    views.setViewVisibility(R.id.session_scroll, View.INVISIBLE);
    views.setViewVisibility(R.id.session_scroll, View.VISIBLE);
    manager.partiallyUpdateAppWidget(ids, views);
  }

  private static final long PROVIDER_RUN = android.os.SystemClock.elapsedRealtimeNanos();

  @Override public void onDisabled(Context context) {
    ((com.riseon.cockdex.ClaudexApplication)context.getApplicationContext()).maintainWidget();
    if (expiry != null) MAIN.removeCallbacks(expiry);
    expiry = null;
    android.app.AlarmManager alarms = context.getSystemService(android.app.AlarmManager.class);
    if (alarms != null) alarms.cancel(tick(context));
    ticking = false;
    android.app.job.JobScheduler jobs = context.getSystemService(android.app.job.JobScheduler.class);
    if (jobs != null) jobs.cancel(EXPIRY_JOB);
  }

  /** List contents are loaded off the UI thread, without an extra network request. */
  public static final class SessionsService extends RemoteViewsService {
    @Override public RemoteViewsFactory onGetViewFactory(Intent intent) {
      return new Sessions(getApplicationContext());
    }
  }

  private static final class Row {
    final String id;
    String name;
    String owner;
    Boolean claude; // Whose chat it is, once known.
    long at;
    boolean active, pending, unread;
    boolean behind; // Agents or commands still at work, whether or not it has answered.
    boolean atWork() { return active || behind; }
    Row(String id, String name, long at) { this.id = id; this.name = name; this.at = at; }
  }

  private static final class Sessions implements RemoteViewsService.RemoteViewsFactory {
    private final Context app;
    private volatile List<Row> rows = new ArrayList<>();
    Sessions(Context app) { this.app = app; }
    @Override public void onCreate() {}
    @Override public void onDestroy() { rows = new ArrayList<>(); }
    @Override public void onDataSetChanged() {
      JSONObject snapshot = readSnapshot(app);
      long age = snapshot == null ? -1 : System.currentTimeMillis() - snapshot.optLong("updated_epoch") * 1000L;
      if (age < 0 || snapshot.has("error")) { rows = new ArrayList<>(); return; }
      Map<String, Row> indexed = new LinkedHashMap<>();
      // The widget shows the list the app shows, so it follows the same filter.
      JSONObject view = listView(app);
      java.util.Set<String> hidden = new java.util.HashSet<>();
      try {
        String secret = ((com.riseon.cockdex.ClaudexApplication) app).nativeSavedPeer();
        if (secret == null) { rows = new ArrayList<>(); return; }
        StringBuilder owner = new StringBuilder();
        for (byte b : java.security.MessageDigest.getInstance("SHA-256").digest(secret.getBytes(StandardCharsets.UTF_8)))
          owner.append(String.format(Locale.US, "%02x", b & 255));
        File cache = new File(app.getFilesDir(), "cockdex-sessions.json");
        if (cache.isFile()) {
          JSONObject saved = new JSONObject(new String(Files.readAllBytes(cache.toPath()), StandardCharsets.UTF_8));
          JSONArray chats = saved.optJSONArray("chats");
          if (owner.toString().equals(saved.optString("owner")) && chats != null) {
            for (int i = 0; i < chats.length(); i++) {
              JSONObject c = chats.optJSONObject(i);
              if (c == null) continue;
              String id = c.optString("id");
              if (!valid(id)) continue;
              if (!shown(view, c.optString("kind"))) { hidden.add(id); continue; }
              long at = c.optLong("updated_epoch", c.optLong("updated"));
              Row row = new Row(id, c.optString("name", "Phiên"), at > 10000000000L ? at / 1000 : at);
              String kind = c.optString("kind");
              if ("Claude".equals(kind) || "Claude CLI".equals(kind)) row.claude = true;
              else if ("Desktop".equals(kind) || "CLI".equals(kind) || "Agent".equals(kind)) row.claude = false;
              indexed.put(id, row);
            }
          }
        }
      } catch (Exception ignored) { /* Still display the current feed if the list cache is unavailable. */ }
      JSONArray ids = snapshot.optJSONArray("active_ids"), names = snapshot.optJSONArray("active");
      JSONObject since = snapshot.optJSONObject("active_since");
      if (ids != null) for (int i = 0; i < ids.length(); i++) {
        String id = ids.optString(i);
        if (!valid(id) || hidden.contains(id)) continue;
        Row row = indexed.get(id);
        String title = names == null ? "" : names.optString(i);
        if (row == null) indexed.put(id, row = new Row(id, "Phiên", 0));
        if (!title.isEmpty()) row.name = title;
        row.active = age < FRESH_MS;
        if (row.active) row.at = since == null ? 0 : since.optLong(id);
      }
      // An idle session can need attention before the main activity has ever
      // cached its list. Resolve its real host title instead of dropping it or
      // manufacturing a label from the UUID.
      JSONObject attentionTitles = snapshot.optJSONObject("attention_titles");
      JSONArray unread = snapshot.optJSONArray("unread_ids");
      if (unread != null) for (int i = 0; i < unread.length(); i++) {
        if (hidden.contains(unread.optString(i))) continue;
        Row row = attentionRow(indexed, unread.optString(i), attentionTitles);
        if (row != null) row.unread = true;
      }
      JSONArray pending = snapshot.optJSONArray("pending_ids");
      if (age < FRESH_MS && pending != null) for (int i = 0; i < pending.length(); i++) {
        if (hidden.contains(pending.optString(i))) continue;
        Row row = attentionRow(indexed, pending.optString(i), attentionTitles);
        if (row != null) row.pending = true;
      }
      JSONArray behind = snapshot.optJSONArray("behind_ids");
      if (age < FRESH_MS && behind != null) for (int i = 0; i < behind.length(); i++) {
        if (hidden.contains(behind.optString(i))) continue;
        Row row = attentionRow(indexed, behind.optString(i), attentionTitles);
        if (row != null) row.behind = true;
      }
      List<Row> next = new ArrayList<>(indexed.values());
      JSONArray claudes = snapshot.optJSONArray("claude_ids");
      java.util.Set<String> claude = new java.util.HashSet<>();
      if (claudes != null) for (int i = 0; i < claudes.length(); i++) claude.add(claudes.optString(i));
      for (Row row : next) {
        row.owner = snapshot.optString("owner");
        String known = ((com.riseon.cockdex.ClaudexApplication)app).conversationAppOwner(row.id);
        if ("claude".equals(known)) row.claude = true;
        else if ("codex".equals(known)) row.claude = false;
        // claude_ids covers only attention/working rows in this snapshot, not
        // every old cached session. Absence outside that set is not Codex proof.
        if (row.claude == null && claudes != null && (row.active || row.pending || row.unread || row.behind))
          row.claude = claude.contains(row.id);
      }
      next.sort((a, b) -> a.pending != b.pending ? Boolean.compare(b.pending, a.pending)
          : a.atWork() != b.atWork() ? Boolean.compare(b.atWork(), a.atWork()) : Long.compare(b.at, a.at));
      rows = next;
    }
    /** What is chosen in the app's list, or null where nothing was. */
    private static JSONObject listView(Context app) {
      try {
        File file = new File(app.getFilesDir(), "session-views.json");
        if (!file.isFile()) return null;
        return new JSONObject(new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8)).optJSONObject("sessions");
      } catch (Exception ex) { return null; }
    }
    /** The rule of session_list.rs: where a chat runs, and whose it is. */
    private static boolean shown(JSONObject view, String kind) {
      if (view == null) return true;
      int source = view.optInt("source"), owner = view.optInt("owner", source == 4 ? 2 : 0);
      boolean claude = kind.startsWith("Claude");
      if (owner == 1 && claude || owner == 2 && !claude) return false;
      return source == 1 ? kind.equalsIgnoreCase("Desktop") || kind.equals("Claude")
          : source == 2 ? kind.equalsIgnoreCase("CLI") || kind.equals("Claude CLI")
          : source != 3 || kind.equalsIgnoreCase("Agent");
    }
    private static Row attentionRow(Map<String, Row> indexed, String id, JSONObject titles) {
      if (!valid(id)) return null;
      Row row = indexed.get(id);
      Object value = titles == null ? null : titles.opt(id);
      String title = value instanceof String ? ((String)value).trim() : "";
      if (row == null && !title.isEmpty()) indexed.put(id, row = new Row(id, title, 0));
      else if (row != null && !title.isEmpty()) row.name = title;
      return row;
    }
    private static boolean valid(String id) {
      try { return java.util.UUID.fromString(id).toString().equalsIgnoreCase(id); }
      catch (IllegalArgumentException ex) { return false; }
    }
    @Override public int getCount() { return rows.size(); }
    @Override public int getViewTypeCount() { return 1; }
    @Override public boolean hasStableIds() { return true; }
    @Override public long getItemId(int index) {
      List<Row> current = rows;
      return index >= 0 && index < current.size() ? java.util.UUID.fromString(current.get(index).id).getLeastSignificantBits() : -1;
    }
    @Override public RemoteViews getLoadingView() { return null; }
    @Override public RemoteViews getViewAt(int index) {
      List<Row> current = rows;
      if (index < 0 || index >= current.size()) return null;
      Row row = current.get(index);
      RemoteViews v = new RemoteViews(app.getPackageName(), R.layout.widget_session);
      v.setTextViewText(R.id.session_title, row.name);
      v.setViewVisibility(R.id.session_owner, row.claude == null ? View.INVISIBLE : View.VISIBLE);
      if (row.claude != null) {
        v.setImageViewResource(R.id.session_owner, row.claude ? R.drawable.ic_claude : R.drawable.ic_codex);
        v.setContentDescription(R.id.session_owner, row.claude ? "Claude" : "Codex");
      }
      long delta = Math.max(0, System.currentTimeMillis() / 1000L - row.at);
      String time = delta < 60 ? (row.active ? delta + "s" : "Vừa xong")
          : delta < 3600 ? delta / 60 + " phút" : delta < 86400 ? delta / 3600 + " giờ" : delta / 86400 + " ngày";
      if (row.at <= 0) time = row.active ? "Đang chạy" : "";
      else if (!row.active && delta >= 60) time += " trước";
      boolean unread = row.unread && !row.active && !row.pending;
      v.setTextViewText(R.id.session_status, row.pending ? "Cần trả lời" : time);
      // The launcher counts on by itself; nothing of ours runs for it.
      boolean counts = row.active && !row.pending && row.at > 0;
      v.setViewVisibility(R.id.session_status, counts ? View.GONE : View.VISIBLE);
      v.setViewVisibility(R.id.session_clock, counts ? View.VISIBLE : View.GONE);
      v.setChronometer(R.id.session_clock, android.os.SystemClock.elapsedRealtime() - delta * 1000L, null, counts);
      v.setTextColor(R.id.session_status, app.getColor(row.pending ? R.color.widget_accent : R.color.widget_muted));
      boolean behind = row.behind && !row.active && !row.pending;
      v.setViewVisibility(R.id.session_dot, unread || row.atWork() && !row.pending ? View.VISIBLE : View.GONE);
      v.setImageViewResource(R.id.session_dot, unread && behind ? R.drawable.widget_unread_behind
          : unread ? R.drawable.widget_unread : behind ? R.drawable.widget_behind : R.drawable.widget_running);
      v.setContentDescription(R.id.session_line, (row.claude == null ? "" : row.claude ? "Claude, " : "Codex, ") + row.name + (row.active && !row.pending ? ", đang chạy" : (unread ? ", chưa đọc" : "") + (behind ? ", còn việc chạy nền" : "")) + ", " + (row.pending ? "Cần trả lời" : time));
      v.setOnClickFillInIntent(R.id.session_line, new Intent().putExtra("noticeThread", "feed:" + row.id).putExtra("noticeOwner", row.owner));
      return v;
    }
  }

  /** Called by the background PeerLink feed, without opening the activity. */
  public static synchronized void refreshFromJson(Context context, String raw, String owner) {
    if (raw == null || raw.trim().isEmpty()) return;
    try {
      JSONObject value = new JSONObject(raw);
      if (value.has("error") || (!value.has("hours") && !value.has("reported_hours"))) return;
      com.riseon.cockdex.ClaudexApplication app = (com.riseon.cockdex.ClaudexApplication)context.getApplicationContext();
      if (!app.acceptsNoticeOwner(owner)) return;
      JSONArray chats = value.optJSONArray("chats");
      if (chats != null) app.cacheNoticeSources(owner, chats.toString());
      value.put("owner", owner);
      value.put("updated_epoch", System.currentTimeMillis() / 1000L);
      File file = new File(context.getFilesDir(), "cockdex-stats.json");
      File tmp = new File(file.getPath() + ".feed.tmp");
      Files.write(tmp.toPath(), value.toString().getBytes(StandardCharsets.UTF_8));
      if (!app.acceptsNoticeOwner(owner)) { tmp.delete(); return; }
      if (!tmp.renameTo(file)) return;
      android.util.Log.i("ClaudexWidget", "Paired background snapshot committed");
      publish(context, AppWidgetManager.getInstance(context));
    } catch (Exception ignored) { }
  }

  private static JSONObject readSnapshot(Context context) {
    try {
      File file = new File(context.getFilesDir(), "cockdex-stats.json");
      if (!file.isFile()) return null;
      JSONObject value = new JSONObject(new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8));
      com.riseon.cockdex.ClaudexApplication app = (com.riseon.cockdex.ClaudexApplication)context.getApplicationContext();
      return app.acceptsNoticeOwner(value.optString("owner")) ? value : null;
    } catch (Exception ignored) { return null; }
  }

  private static String metric(JSONObject value, String primary, String fallback, String partial, String suffix) {
    String amount = number(value, primary, fallback);
    if ("—".equals(amount)) return amount;
    return amount + suffix;
  }

  private static String number(JSONObject value, String primary, String fallback) {
    Object raw = value.opt(primary);
    if ((raw == null || raw == JSONObject.NULL) && fallback != null) raw = value.opt(fallback);
    if (raw == null || raw == JSONObject.NULL) return "—";
    if (raw instanceof Number) {
      double n = ((Number) raw).doubleValue();
      if (Math.rint(n) == n || n >= 100) return String.format(Locale.US, "%.0f", n);
      return String.format(Locale.US, "%.1f", n);
    }
    return String.valueOf(raw);
  }
}
