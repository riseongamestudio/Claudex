package com.riseon.cockdex;

import android.app.Notification;
import android.app.PendingIntent;
import android.app.RemoteInput;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import java.util.ArrayList;
import org.json.JSONArray;
import org.json.JSONObject;

/** Answers a waiting question from its notice, without opening the app. */
public final class QuestionActions extends BroadcastReceiver {
    private static final String TYPED = "typed";
    private static final int BUTTONS = 3; // As many as Android draws.

    interface Say { void text(String question); }

    private static JSONObject rpc(ClaudexApplication app, JSONObject body) throws Exception {
        System.loadLibrary("claudex_native_ui");
        String reply = NativeBubbleBridge.request(app.nativeSavedPeer(), body.toString());
        return reply == null ? new JSONObject() : new JSONObject(reply);
    }

    /** Put the choices on a notice just posted. One plain question only: what
     * needs more than a press or a line is answered in the app. */
    static void offer(ClaudexApplication app, String tag, String owner, String session,
            Notification.Builder notice, Say say) {
        new Thread(() -> {
            try {
                JSONArray cards = rpc(app, new JSONObject().put("action", "questions").put("thread", session)).optJSONArray("requests");
                if (cards == null || cards.length() != 1) return;
                JSONObject card = cards.getJSONObject(0);
                JSONArray questions = card.optJSONArray("questions");
                if (!card.optBoolean("can_answer") || !card.isNull("delivery") && !card.optString("delivery").isEmpty()
                        || questions == null || questions.length() != 1) return;
                JSONObject question = questions.getJSONObject(0);
                if (question.optBoolean("multiSelect") || question.optBoolean("isSecret")) return;
                String signature = card.getString("signature"), id = question.getString("id");
                JSONArray options = question.optJSONArray("options");
                int count = options == null ? 0 : options.length();
                boolean other = count == 0 || question.optBoolean("isOther");
                Intent answer = new Intent(app, QuestionActions.class).putExtra("tag", tag).putExtra("owner", owner)
                        .putExtra("session", session).putExtra("signature", signature).putExtra("question", id);
                ArrayList<Notification.Action> actions = new ArrayList<>();
                if (count <= BUTTONS) for (int i = 0; i < count; i++) {
                    String option = options.getString(i);
                    actions.add(action(app, option, new Intent(answer).putExtra("option", option), signature + "/" + i, null));
                }
                if (count > BUTTONS || other && count < BUTTONS) {
                    RemoteInput.Builder typed = new RemoteInput.Builder(TYPED).setLabel(other ? "Nhập câu trả lời" : "Chọn câu trả lời")
                            .setAllowFreeFormInput(other);
                    if (count > BUTTONS) {
                        CharSequence[] choices = new CharSequence[count];
                        for (int i = 0; i < count; i++) choices[i] = options.getString(i);
                        typed.setChoices(choices);
                    }
                    actions.add(action(app, count == 0 || count > BUTTONS ? "Trả lời" : "Trả lời khác", answer, signature, typed.build()));
                }
                String text = question.optString("question").trim();
                if (!text.isEmpty()) say.text(text.length() > 900 ? text.substring(0, 900) + "…" : text);
                notice.setActions(actions.toArray(new Notification.Action[0]));
                app.replaceNotice(tag, notice);
            } catch (Exception | LinkageError unavailable) {
                android.util.Log.w("ClaudexFeed", "Notice choices unavailable");
            }
        }, "ClaudexChoices").start();
    }

    private static Notification.Action action(ClaudexApplication app, String label, Intent intent, String key, RemoteInput typed) {
        int flags = PendingIntent.FLAG_UPDATE_CURRENT;
        // The typed words are filled in by the system.
        if (typed == null) flags |= PendingIntent.FLAG_IMMUTABLE;
        else if (Build.VERSION.SDK_INT >= 31) flags |= PendingIntent.FLAG_MUTABLE;
        PendingIntent press = PendingIntent.getBroadcast(app, 0, intent.setData(Uri.parse("cockdex://answer/" + key)), flags);
        Notification.Action.Builder action = new Notification.Action.Builder(
                android.graphics.drawable.Icon.createWithResource(app, app.notificationIcon()), label, press);
        if (typed != null) action.addRemoteInput(typed);
        // An answer can let work go ahead: not from a locked screen.
        if (Build.VERSION.SDK_INT >= 31) action.setAuthenticationRequired(true);
        return action.build();
    }

    @Override public void onReceive(Context context, Intent intent) {
        ClaudexApplication app = (ClaudexApplication) context.getApplicationContext();
        // Old bubbles can still carry their pre-update delete intent.
        if ("cockdex-chats".equals(intent.getAction())) return;
        String tag = intent.getStringExtra("tag"), session = intent.getStringExtra("session");
        String option = intent.getStringExtra("option");
        Bundle typed = RemoteInput.getResultsFromIntent(intent);
        CharSequence words = typed == null ? null : typed.getCharSequence(TYPED);
        String value = option != null ? option : words == null ? "" : words.toString().trim();
        if (tag == null || session == null || value.isEmpty() || !app.acceptsNoticeOwner(intent.getStringExtra("owner"))) return;
        app.noteNotice(tag, "Đang gửi: " + value);
        PendingResult done = goAsync();
        new Thread(() -> {
            boolean accepted = false;
            try {
                JSONObject answers = new JSONObject().put(intent.getStringExtra("question"),
                        new JSONObject().put("answers", new JSONArray().put(value)));
                accepted = "accepted".equals(rpc(app, new JSONObject().put("action", "answer").put("thread", session)
                        .put("signature", intent.getStringExtra("signature"))
                        .put("response", new JSONObject().put("answers", answers))).optString("state"));
            } catch (Exception | LinkageError unavailable) { /* Said below. */ }
            // Never sent twice: the app shows whether it arrived.
            if (accepted) app.clearQuestion(session);
            else app.noteNotice(tag, "Chưa rõ đã nhận chưa. Mở phiên để xem.");
            done.finish();
        }, "ClaudexAnswer").start();
    }
}
