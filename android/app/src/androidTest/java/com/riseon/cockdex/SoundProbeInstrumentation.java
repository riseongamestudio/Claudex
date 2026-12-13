package com.riseon.cockdex;

import android.app.Activity;
import android.app.Instrumentation;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.content.Context;
import android.media.MediaPlayer;
import android.os.Bundle;
import android.service.notification.StatusBarNotification;

public final class SoundProbeInstrumentation extends Instrumentation {
    @Override public void onCreate(Bundle args) { super.onCreate(args); start(); }

    @Override public void onStart() {
        Bundle result = new Bundle();
        Context context = getTargetContext();
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        String thread = "00000000-0000-4000-8000-000000000040";
        int code = Activity.RESULT_CANCELED;
        try {
            if (!RequestAlerts.allowed(context)) throw new AssertionError("Notifications disabled");
            for (boolean question : new boolean[]{true, false}) {
                String key = question ? "qa040_question" : "qa040_done";
                String tone = question ? "cockdex_question" : "cockdex_done";
                for (int n = 0; n < 2; n++) {
                    if (question) RequestAlerts.deliver(context, "fixture", thread, key, "Cockdex QA", "Question");
                    else RequestAlerts.completed(context, "fixture", thread, key, "Cockdex QA", "Completed");
                    Thread.sleep(900);
                }
                int count = 0;
                for (StatusBarNotification status : manager.getActiveNotifications()) {
                    if (!key.equals(status.getTag())) continue;
                    count++;
                    Notification notification = status.getNotification();
                    NotificationChannel channel = manager.getNotificationChannel(notification.getChannelId());
                    if ((notification.flags & Notification.FLAG_ONLY_ALERT_ONCE) == 0
                            || !channel.getSound().toString().equals("android.resource://com.riseon.cockdex/raw/" + tone))
                        throw new AssertionError("Unexpected channel " + channel.getId());
                    MediaPlayer player = MediaPlayer.create(context, channel.getSound());
                    if (player == null) throw new AssertionError("Undecodable sound");
                    result.putInt(tone, player.getDuration());
                    player.release();
                }
                if (count != 1) throw new AssertionError("Expected one notification, got " + count);
            }
            code = Activity.RESULT_OK;
        } catch (Throwable error) {
            result.putString("failure", error.toString());
        } finally {
            RequestAlerts.resolved(context, "qa040_question");
            RequestAlerts.resolved(context, "qa040_done");
            finish(code, result);
        }
    }
}
