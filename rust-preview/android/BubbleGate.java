package com.riseon.cockdex;

import android.content.ContentValues;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.IBinder;
import android.os.ParcelFileDescriptor;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;

/** What a bubble asks of the app. A bubble draws the app's own chat in a
 * process of its own, and one phone may hold only one connection to the
 * computer, so its requests go through the app's. Private to this package. */
public final class BubbleGate extends android.content.ContentProvider {
    private static final int LARGEST = 64 << 20;
    private static Uri here(android.content.Context context) {
        return Uri.parse("content://" + context.getPackageName() + ".bubble");
    }

    /** One request; the reply starts with 0, an error with 1. */
    static String ask(android.content.Context context, String body) {
        try {
            ParcelFileDescriptor[] question = ParcelFileDescriptor.createPipe();
            ParcelFileDescriptor[] answer = ParcelFileDescriptor.createPipe();
            Bundle ends = new Bundle();
            ends.putParcelable("question", question[0]);
            ends.putParcelable("answer", answer[1]);
            new Thread(() -> {
                try (OutputStream out = new ParcelFileDescriptor.AutoCloseOutputStream(question[1])) {
                    out.write(body.getBytes(StandardCharsets.UTF_8));
                } catch (IOException gone) { /* The empty reply tells. */ }
            }, "ClaudexBubbleAsk").start();
            new Thread(() -> {
                try { context.getContentResolver().call(here(context), "ask", null, ends); }
                catch (RuntimeException gone) { /* The empty reply tells. */ }
                finally { close(question[0]); close(answer[1]); }
            }, "ClaudexBubbleCall").start();
            // The length goes first. The end of the pipe comes only when the app's
            // process collects its copy of this bundle, seconds after the reply.
            try (DataInputStream in = new DataInputStream(new ParcelFileDescriptor.AutoCloseInputStream(answer[0]))) {
                int size = in.readInt();
                if (size > 0 && size <= LARGEST) {
                    byte[] reply = new byte[size];
                    in.readFully(reply);
                    return new String(reply, StandardCharsets.UTF_8);
                }
            }
        } catch (IOException | RuntimeException unavailable) { /* Said below. */ }
        return "1Mất kết nối với Claudex";
    }

    /** Bring up the bubble of a chat, or without one that of the list. */
    static boolean open(android.content.Context context, String session, String title) {
        try {
            Bundle more = new Bundle();
            more.putString("title", title);
            Bundle answer = context.getContentResolver().call(here(context), "bubble", session, more);
            return answer != null && answer.getBoolean("open");
        } catch (RuntimeException unavailable) { return false; }
    }

    static void tell(android.content.Context context, String what, String session, IBinder life) {
        Bundle more = new Bundle();
        more.putBinder("life", life);
        try { context.getContentResolver().call(here(context), what, session, more); }
        catch (RuntimeException unavailable) { android.util.Log.w("ClaudexBubble", "App unavailable"); }
    }

    @Override public Bundle call(String method, String session, Bundle more) {
        ClaudexApplication app = (ClaudexApplication) getContext().getApplicationContext();
        if (more == null) return null;
        more.setClassLoader(ParcelFileDescriptor.class.getClassLoader());
        if ("ask".equals(method)) {
            ParcelFileDescriptor question = more.getParcelable("question"), answer = more.getParcelable("answer");
            if (question == null || answer == null) return null;
            try (InputStream in = new ParcelFileDescriptor.AutoCloseInputStream(question);
                 DataOutputStream out = new DataOutputStream(new ParcelFileDescriptor.AutoCloseOutputStream(answer))) {
                String reply;
                try {
                    String body = read(in);
                    System.loadLibrary("claudex_native_ui");
                    reply = NativeBubbleBridge.peer(app.nativeSavedPeer(), body);
                } catch (Exception | LinkageError unavailable) { reply = null; }
                byte[] bytes = reply == null ? new byte[0] : reply.getBytes(StandardCharsets.UTF_8);
                out.writeInt(bytes.length);
                out.write(bytes);
            } catch (IOException gone) { /* The bubble closed. */ }
        } else if ("bubble".equals(method)) {
            Bundle answer = new Bundle();
            answer.putBoolean("open", session == null ? app.openList() : app.openChat(session, more.getString("title")));
            return answer;
        } else if ("open".equals(method)) {
            app.setPendingNoticeThread("feed:" + session, app.nativePeerOwner());
        } else if ("shown".equals(method) || "hidden".equals(method)) {
            app.bubbleShown(session, "shown".equals(method), more.getBinder("life"));
        }
        return null;
    }

    private static String read(InputStream in) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        byte[] part = new byte[65536];
        for (int count; (count = in.read(part)) != -1;) bytes.write(part, 0, count);
        return new String(bytes.toByteArray(), StandardCharsets.UTF_8);
    }
    private static void close(ParcelFileDescriptor end) {
        try { end.close(); } catch (IOException ignored) { }
    }

    @Override public boolean onCreate() { return true; }
    @Override public Cursor query(Uri uri, String[] a, String b, String[] c, String d) { return null; }
    @Override public String getType(Uri uri) { return null; }
    @Override public Uri insert(Uri uri, ContentValues values) { return null; }
    @Override public int delete(Uri uri, String a, String[] b) { return 0; }
    @Override public int update(Uri uri, ContentValues values, String a, String[] b) { return 0; }
}
