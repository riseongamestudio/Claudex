package com.riseon.cockdex.rust;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.widget.RemoteViews;
import org.json.JSONArray;
import org.json.JSONObject;

/** Lightweight home-screen view of the same metrics used by the phone monitor. */
public final class StatsWidget extends AppWidgetProvider {
  private static final int FLAGS = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;

  private static final java.util.concurrent.atomic.AtomicBoolean busy=new java.util.concurrent.atomic.AtomicBoolean();
  @Override public void onReceive(Context context, Intent intent) {
    String action=intent.getAction();
    if (!AppWidgetManager.ACTION_APPWIDGET_UPDATE.equals(action)&&!"com.riseon.cockdex.rust.UPDATE_STATS".equals(action)) {super.onReceive(context,intent);return;}
    if(AppWidgetManager.getInstance(context).getAppWidgetIds(new ComponentName(context, StatsWidget.class)).length==0||!busy.compareAndSet(false,true))return;
    final PendingResult pending=goAsync();
    new Thread(()->{
     try{
      JSONObject data=new JSONObject(MainActivity.savedCall(context,"{\"action\":\"metrics\"}"));
      if(!data.has("error"))publish(context,data);
     }catch(Exception ignored){}finally{busy.set(false);pending.finish();}
    },"cockdex-stats-widget").start();
  }
  static void publish(Context context,JSONObject result) {
    AppWidgetManager manager=AppWidgetManager.getInstance(context);
    int[] ids=manager.getAppWidgetIds(new ComponentName(context,StatsWidget.class));
    if(ids.length==0)return;
    Intent open=new Intent(context,MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK|Intent.FLAG_ACTIVITY_CLEAR_TOP);
    PendingIntent tap=PendingIntent.getActivity(context,0,open,FLAGS);
      String five = "—", week = "—", speed = "—", auth = "—";
      try {

        if (!result.has("error")) {
          five = number(result, "reported_hours", "hours");
          week = number(result, "week", null);
          if (result.has("speed") && !result.isNull("speed")) speed = number(result, "speed", null);
          auth = number(result, "auth", null);
        } 
      } catch (Exception e) { five=week=speed=auth="—"; }
      final String f=five,w=week,s=speed,a=auth;

        RemoteViews fresh = new RemoteViews(context.getPackageName(), R.layout.widget_stats);
        fresh.setOnClickPendingIntent(R.id.widget_root, tap);
        fresh.setTextViewText(R.id.widget_five, f + "%");
        fresh.setTextViewText(R.id.widget_week, w + "%");
        fresh.setTextViewText(R.id.widget_speed, s + "%/h");
        fresh.setTextViewText(R.id.widget_auth, a);
        JSONArray names = result.optJSONArray("active");
        int[] rows = {R.id.widget_active_1,R.id.widget_active_2,R.id.widget_active_3,R.id.widget_active_4};
        if (result.has("error") || names == null || names.length() == 0) {
          fresh.setTextViewText(rows[0], result.has("error") ? "Mất kết nối" : "Không có phiên đang chạy");
          fresh.setViewVisibility(rows[1], android.view.View.GONE); fresh.setViewVisibility(rows[2], android.view.View.GONE); fresh.setViewVisibility(rows[3], android.view.View.GONE);
        } else {
          for (int i=0;i<rows.length;i++) {
            if (i<names.length()) { fresh.setTextViewText(rows[i], "●  "+names.optString(i,"Phiên")); fresh.setViewVisibility(rows[i], android.view.View.VISIBLE); }
            else fresh.setViewVisibility(rows[i], android.view.View.GONE);
          }
        }
        fresh.setTextViewText(R.id.widget_updated, result.has("error")?"Mất kết nối":"Cập nhật "+android.text.format.DateFormat.format("HH:mm",System.currentTimeMillis()));
        manager.updateAppWidget(ids, fresh);
  }

  private static String number(JSONObject value, String primary, String fallback) {
    Object x = value.opt(primary);
    if ((x == null || x == JSONObject.NULL) && fallback != null) x = value.opt(fallback);
    if (x == null || x == JSONObject.NULL) return "—";
    if (x instanceof Number) return String.format(java.util.Locale.US, "%.1f", ((Number)x).doubleValue()).replaceFirst("\\.0$", "");
    return String.valueOf(x);
  }
}
