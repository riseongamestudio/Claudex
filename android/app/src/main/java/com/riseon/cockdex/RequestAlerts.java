package com.riseon.cockdex;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.RemoteInput;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.media.AudioAttributes;
import android.provider.Settings;
import android.os.Build;
import java.util.HashMap;
import java.util.Map;

final class RequestAlerts {
    static final String ENABLED = "request_alerts_enabled";
    static final String OPEN_REQUEST = "com.riseon.cockdex.OPEN_REQUEST";
    private static final String REQUEST_CHANNEL = "cockpit-requests";
    private static final int REQUEST_ID = 2;
    private static final String RESOLVED = "resolved_notifications";
    static final String ACTION = "com.riseon.cockdex.NOTIFICATION_CHOICE";
    static final String REPLY = "cockdex_notification_answer";

    private RequestAlerts() {}

    // Existing channel tones are immutable. Keep user-configured channels intact.
    static synchronized String alertChannel(Context context, boolean question) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        String legacy = question ? REQUEST_CHANNEL : "cockdex-completed";
        String id = legacy + "-tones-v1";
        int importance = question ? NotificationManager.IMPORTANCE_HIGH : NotificationManager.IMPORTANCE_DEFAULT;
        if (manager.getNotificationChannel(id) != null) return id;
        NotificationChannel old = manager.getNotificationChannel(legacy);
        if (old != null && (old.getImportance() != importance
                || !Settings.System.DEFAULT_NOTIFICATION_URI.equals(old.getSound())
                || old.shouldVibrate() || old.shouldShowLights() || !old.canShowBadge()
                || old.canBypassDnd() || old.getGroup() != null
                || (Build.VERSION.SDK_INT >= 29 && old.hasUserSetImportance())
                || (Build.VERSION.SDK_INT >= 30 && old.hasUserSetSound()))) {
            return legacy;
        }
        NotificationChannel channel = new NotificationChannel(id,
                question ? "Câu hỏi và yêu cầu duyệt" : "Tác vụ hoàn thành", importance);
        Uri sound = new Uri.Builder().scheme("android.resource").authority(context.getPackageName())
                .appendPath("raw").appendPath(question ? "cockdex_question" : "cockdex_done").build();
        channel.setSound(sound, new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_NOTIFICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build());
        manager.createNotificationChannel(channel);
        return id;
    }

    static void removeLegacyMonitoring(Context context, SharedPreferences preferences) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        String legacyChannel = "cockpit-monitoring";
        if (manager.getNotificationChannel(legacyChannel) != null) {
            manager.cancel(1);
            manager.deleteNotificationChannel(legacyChannel);
        }
        if (preferences.contains("request_alerts_seen") || preferences.contains("request_alerts_server")) {
            preferences.edit().remove("request_alerts_seen").remove("request_alerts_server").apply();
        }
    }

    static boolean allowed(Context context) {
        return (Build.VERSION.SDK_INT < 33
                || context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)
                && context.getSystemService(NotificationManager.class).areNotificationsEnabled();
    }

    static boolean validRequest(String thread, String key) {
        return thread != null && thread.matches("[a-f0-9A-F]{8}(-[a-f0-9A-F]{4}){3}-[a-f0-9A-F]{12}")
                && key != null && key.matches("[A-Za-z0-9_-]{1,128}");
    }

    static synchronized void markResolved(Context context, String server, String thread, String key) {
        SharedPreferences preferences = context.getSharedPreferences(RESOLVED, Context.MODE_PRIVATE);
        Map<String, Long> entries = new HashMap<>();
        for (Map.Entry<String, ?> entry : preferences.getAll().entrySet()) {
            if (entry.getValue() instanceof Long) entries.put(entry.getKey(), (Long) entry.getValue());
        }
        NotificationLifecycle.resolve(entries, server + "/" + thread + "/" + key, System.currentTimeMillis());
        SharedPreferences.Editor edit = preferences.edit().clear();
        for (Map.Entry<String, Long> entry : entries.entrySet()) edit.putLong(entry.getKey(), entry.getValue());
        edit.commit();
        NotificationActionReceiver.clear(context, server, thread, key);
        resolved(context, key);
    }

    static synchronized boolean wasResolved(Context context, String server, String thread, String key) {
        return context.getSharedPreferences(RESOLVED, Context.MODE_PRIVATE)
                .getLong(server + "/" + thread + "/" + key, 0) > System.currentTimeMillis();
    }

    static void deliver(Context context, String server, String thread, String key, String title, String detail) {
        deliver(context, server, thread, key, title, detail, null, null);
    }

    static void deliver(Context context, String server, String thread, String key, String title, String detail,
                        String actions, String expiresAt) {
        boolean submitted = !NotificationActionReceiver.state(context, server, thread, key).isEmpty();
        show(context, server, thread, key, title, detail, submitted ? null : actions, expiresAt,
                submitted ? "Đang chờ Codex xác nhận. Chạm để kiểm tra trong Cockdex." : "", false);
    }

    static synchronized void show(Context context, String server, String thread, String key, String title, String detail,
                     String actions, String expiresAt, String status, boolean busy) {
        if (wasResolved(context, server, thread, key)) {
            resolved(context, key);
            return;
        }
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        String channel = alertChannel(context, true);
        Intent intent = new Intent(context, MainActivity.class).setAction(OPEN_REQUEST)
                .setData(new Uri.Builder().scheme("cockdex").authority("request")
                        .appendPath(server).appendPath(thread).appendPath(key).build())
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent open = PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE);
        String text = detail + (status.isEmpty() ? "" : "\n" + status);
        Notification.Builder notification = new Notification.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_request).setContentTitle(title).setContentText(text)
                .setStyle(new Notification.BigTextStyle().bigText(text))
                .setCategory(Notification.CATEGORY_MESSAGE).setVisibility(Notification.VISIBILITY_PRIVATE)
                .setContentIntent(open).setAutoCancel(!busy).setOnlyAlertOnce(true);
        if (busy) notification.setProgress(0, 0, true);
        for (NotificationActions choice : NotificationActions.parse(actions)) {
            Intent action = new Intent(context, NotificationActionReceiver.class).setAction(ACTION)
                    .setData(new Uri.Builder().scheme("cockdex").authority("notification-action")
                            .appendPath(server).appendPath(thread).appendPath(key).appendPath(choice.id).build())
                    .putExtra("title", title).putExtra("body", detail).putExtra("actions", actions)
                    .putExtra("expires_at_ms", expiresAt)
                    .putExtra("operation_id", NotificationActions.operation(server, thread, key, choice.id));
            PendingIntent perform = PendingIntent.getBroadcast(context, 0, action,
                    PendingIntent.FLAG_UPDATE_CURRENT | (choice.reply ? PendingIntent.FLAG_MUTABLE : PendingIntent.FLAG_IMMUTABLE));
            Notification.Action.Builder button = new Notification.Action.Builder(null, choice.label, perform);
            if (choice.reply) button.addRemoteInput(new RemoteInput.Builder(REPLY).setLabel("Nhập câu trả lời").build());
            notification.addAction(button.build());
        }
        manager.notify(key, REQUEST_ID, notification.build());
    }

    static void resolved(Context context, String key) {
        context.getSystemService(NotificationManager.class).cancel(key, REQUEST_ID);
    }

    static void completed(Context context, String server, String thread, String key, String title, String detail) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        String channel = alertChannel(context, false);
        Intent intent = new Intent(context, MainActivity.class).setAction(OPEN_REQUEST)
                .setData(new Uri.Builder().scheme("cockdex").authority("request")
                        .appendPath(server).appendPath(thread).appendPath(key).build())
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent open = PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE);
        manager.notify(key, REQUEST_ID, new Notification.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_request).setContentTitle(title).setContentText(detail)
                .setStyle(new Notification.BigTextStyle().bigText(detail))
                .setCategory(Notification.CATEGORY_STATUS).setVisibility(Notification.VISIBILITY_PRIVATE)
                .setContentIntent(open).setAutoCancel(true).setOnlyAlertOnce(true).build());
    }

}
