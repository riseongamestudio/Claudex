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
import org.json.JSONArray;
import org.json.JSONObject;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Locale;

/** Native-only home-screen monitor. It never starts the legacy WebView activity. */
public final class NativeStatsWidget extends AppWidgetProvider {
  private static final String ACTION_UPDATE = "com.riseon.cockdex.rust.UPDATE_STATS";
  private static final int FLAGS = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;

  @Override public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
    publish(context, manager);
  }

  @Override public void onReceive(Context context, Intent intent) {
    super.onReceive(context, intent);
    if (AppWidgetManager.ACTION_APPWIDGET_UPDATE.equals(intent.getAction())
        || ACTION_UPDATE.equals(intent.getAction())) {
      publish(context, AppWidgetManager.getInstance(context));
    }
  }

  private static void publish(Context context, AppWidgetManager manager) {
    int[] ids = manager.getAppWidgetIds(new ComponentName(context, NativeStatsWidget.class));
    if (ids.length == 0) return;
    JSONObject snapshot = readSnapshot(context);
    RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget_stats);
    Intent open = new Intent().setComponent(new ComponentName(context, "android.app.NativeActivity"));
    open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP);
    PendingIntent tap = PendingIntent.getActivity(context, 0, open, FLAGS);
    views.setOnClickPendingIntent(R.id.widget_root, tap);
    if (snapshot == null || snapshot.has("error")) {
      views.setTextViewText(R.id.widget_five, "—");
      views.setTextViewText(R.id.widget_week, "—");
      views.setTextViewText(R.id.widget_speed, "—");
      views.setTextViewText(R.id.widget_auth, "—");
      views.setTextViewText(R.id.widget_active_1, "Chưa kết nối");
      hideRows(views);
      views.setTextViewText(R.id.widget_updated, "Chưa có dữ liệu");
    } else {
      views.setTextViewText(R.id.widget_five, number(snapshot, "reported_hours", "hours"));
      views.setTextViewText(R.id.widget_week, number(snapshot, "week", null));
      String speed = number(snapshot, "speed", null);
      views.setTextViewText(R.id.widget_speed, speed);
      views.setTextViewText(R.id.widget_auth, number(snapshot, "auth", null));
      JSONArray active = snapshot.optJSONArray("active");
      int[] rows = {R.id.widget_active_1, R.id.widget_active_2, R.id.widget_active_3, R.id.widget_active_4};
      if (active == null || active.length() == 0) {
        views.setTextViewText(rows[0], "Không có phiên đang chạy");
        hideRows(views);
      } else {
        for (int i = 0; i < rows.length; i++) {
          if (i < active.length()) {
            views.setTextViewText(rows[i], "●  " + active.optString(i, "Phiên"));
            views.setViewVisibility(rows[i], View.VISIBLE);
          } else {
            views.setViewVisibility(rows[i], View.GONE);
          }
        }
      }
      String status = snapshot.optString("status", "Đã cập nhật");
      views.setTextViewText(R.id.widget_updated, status);
    }
    manager.updateAppWidget(ids, views);
  }

  /** Called by the background PeerLink feed, without opening the activity. */
  public static void refreshFromJson(Context context, String raw) {
    if (raw == null || raw.trim().isEmpty()) return;
    try {
      new JSONObject(raw);
      File file = new File(context.getFilesDir(), "cockdex-stats.json");
      File tmp = new File(file.getPath() + ".tmp");
      Files.write(tmp.toPath(), raw.getBytes(StandardCharsets.UTF_8));
      if (!tmp.renameTo(file)) return;
      publish(context, AppWidgetManager.getInstance(context));
    } catch (Exception ignored) { }
  }

  private static void hideRows(RemoteViews views) {
    views.setViewVisibility(R.id.widget_active_1, View.VISIBLE);
    views.setViewVisibility(R.id.widget_active_2, View.GONE);
    views.setViewVisibility(R.id.widget_active_3, View.GONE);
    views.setViewVisibility(R.id.widget_active_4, View.GONE);
  }

  private static JSONObject readSnapshot(Context context) {
    try {
      File file = new File(context.getFilesDir(), "cockdex-stats.json");
      if (!file.isFile()) return null;
      return new JSONObject(new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8));
    } catch (Exception ignored) { return null; }
  }

  private static String number(JSONObject value, String primary, String fallback) {
    Object raw = value.opt(primary);
    if ((raw == null || raw == JSONObject.NULL) && fallback != null) raw = value.opt(fallback);
    if (raw == null || raw == JSONObject.NULL) return "—";
    if (raw instanceof Number) {
      double n = ((Number) raw).doubleValue();
      if (Math.rint(n) == n) return String.format(Locale.US, "%.0f", n);
      return String.format(Locale.US, "%.1f", n);
    }
    return String.valueOf(raw);
  }
}
