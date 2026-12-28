package com.riseon.cockdex;

import android.content.SharedPreferences;
import android.content.ComponentName;
import android.content.Intent;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import com.google.firebase.FirebaseApp;
import com.google.firebase.messaging.FirebaseMessaging;
import com.google.firebase.messaging.FirebaseMessagingService;
import com.google.firebase.messaging.RemoteMessage;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONObject;

/** FCM is a metadata-only wake hint. Private notice content comes from PeerLink. */
public final class NativePushService extends FirebaseMessagingService {
    private static final String STORE = "native-cockdex-push-v1";
    private static final ExecutorService SERIAL = Executors.newSingleThreadExecutor();
    private static final Object STATE = new Object();
    private static final long DAY = 24L * 60 * 60 * 1000;
    private static final long RETRY = 15L * 60 * 1000;
    private static final int PERIODIC_JOB = 0x434e31, WIDGET_JOB = 0x434e32;
    private static boolean tokenRequest;
    /** Bounded encrypted PeerLink RPC, implemented by the native library. */
    private static native String register(String secret, String token,
                                         String installation, boolean enabled, boolean widget);
    /** Returns one authenticated event. Never modifies the ordinary feed cursor. */
    private static native String fetch(String secret, String eventId);

    @Override public void onDeletedMessages() {
        ClaudexApplication app = (ClaudexApplication)getApplication();
        if (app.feedRequested()) queueWidget(app);
        else if (app.widgetInstalled()) com.riseon.cockdex.rust.NativeStatsWidgetV2.queueRefresh(app);
    }

    @Override public void onMessageReceived(RemoteMessage message) {
        ClaudexApplication app = (ClaudexApplication)getApplication();
        if ((!app.feedRequested() && !app.widgetInstalled()) || message.getNotification() != null) return;
        Map<String, String> data = message.getData();
        String owner = data.get("owner"), event = data.get("event_id");
        if (!app.acceptsNoticeOwner(owner) || !canonicalThread(event)) return;
        long expires;
        try { expires = Long.parseLong(data.get("expires_at_ms")); }
        catch (RuntimeException invalid) { return; }
        if (expires <= System.currentTimeMillis()) return;
        try {
            SharedPreferences store = app.getSharedPreferences(STORE, MODE_PRIVATE);
            String token = store.getString("token", "");
            if (!validToken(token)) return;
            String secret = app.nativeSavedPeer();
            if (!owner.equals(ClaudexApplication.peerOwner(secret))) return;
            System.loadLibrary("claudex_native_ui");
            String raw = fetch(secret, event);
            if (raw == null || raw.length() > 131072) return;
            JSONObject fetched = new JSONObject(raw);
            String thread = fetched.optString("thread"), kind = fetched.optString("kind");
            if (!event.equals(fetched.optString("id"))
                    || expires <= System.currentTimeMillis()
                    || !app.acceptsNoticeOwner(owner)) return;
            if ("metrics".equals(kind)) {
                // Only the encrypted peer response can authorize this silent wake.
                // A metrics hint never advances/catches up the notice feed or proves it healthy.
                if (app.widgetInstalled() && installation(store).equals(fetched.optString("installation"))) {
                    android.util.Log.i("ClaudexWidget", "Authenticated metrics hint received");
                    com.riseon.cockdex.rust.NativeStatsWidgetV2.queueRefresh(app);
                }
                return;
            }
            if (!app.feedRequested()) return;
            if ("ready".equals(kind)) {
                if (!installation(store).equals(fetched.optString("installation"))) return;
            } else {
                String source = fetched.optString("source_id");
                if (!canonicalThread(thread) || source.isEmpty() || source.length() > 512
                        || !("question".equals(kind) || "completed".equals(kind) || "worker_failure".equals(kind))) return;
                String tag = NoticeService.digest(NoticeService.digest(secret) + "|" + thread + "|" + kind + "|" + source);
                // Use the original feed id, so hint and polling share persistent dedupe.
                app.notifyFeed(tag, thread, fetched.optString("title", "Claudex"),
                        fetched.optString("body", ""), "question".equals(kind), owner, fetched.optString("source_kind", ""),
                        fetched.has("app_owner") ? fetched.optString("app_owner") : null, "worker_failure".equals(kind));
            }
            if (!markReady(app, owner, token) || !ready(app) || !app.acceptsNoticeOwner(owner)) return;
            app.stopService(new Intent(app, NoticeService.class));
            queueWidget(app);
            android.util.Log.i("ClaudexPush", "Authenticated delivery verified; polling stopped");
        } catch (Exception | LinkageError unavailable) {
            // Do not mark delivered: the regular feed retains the same cursor.
            android.util.Log.w("ClaudexPush", "Authenticated refresh unavailable");
        }
    }

    private static boolean canonicalThread(String thread) {
        if (thread == null) return false;
        try { return UUID.fromString(thread).toString().equalsIgnoreCase(thread); }
        catch (IllegalArgumentException invalid) { return false; }
    }

    @Override public void onNewToken(String token) {
        ClaudexApplication app = (ClaudexApplication)getApplication();
        // A rotated token can replace the stored token, but cannot opt the user in.
        if (!validToken(token)) return;
        rememberToken(app, token);
        if (app.feedRequested() || app.widgetInstalled()) SERIAL.execute(() -> registerCurrent(app, token));
    }

    /** Call after launch, permission changes, feed settings or widget placement.
     * No token is requested unless the feed or a launcher widget is enabled. */
    public static void syncEnabled(ClaudexApplication app) {
        scheduleMaintenance(app);
        if (!app.feedRequested()) clearHealth(app);
        if (!app.feedRequested() && !app.widgetInstalled()) {
            SERIAL.execute(() -> unregisterCurrent(app));
            return;
        }
        SharedPreferences store = app.getSharedPreferences(STORE, MODE_PRIVATE);
        String owner = app.nativePeerOwner();
        long now = System.currentTimeMillis();
        synchronized (STATE) {
            String token = store.getString("token", "");
            boolean unchanged = registrationMatches(app, store, owner, token);
            long registered = store.getLong("registered_at", 0), attempt = store.getLong("attempt_at", 0);
            if (tokenRequest || (unchanged && (!app.feedRequested() || healthy(store, owner, token, now))
                    && now >= registered && now - registered < DAY)
                    || (unchanged && now >= attempt && now - attempt < RETRY)) return;
            tokenRequest = true;
            store.edit().putLong("attempt_at", now).apply();
        }
        try {
            if (FirebaseApp.initializeApp(app) == null) { finishTokenRequest(); return; }
            FirebaseMessaging.getInstance().getToken().addOnCompleteListener(result -> {
                finishTokenRequest();
                if (!result.isSuccessful()) {
                    Throwable cause = result.getException();
                    String reason = "unavailable";
                    for (int i=0; cause!=null && i<5; ++i, cause=cause.getCause()) {
                        String detail = String.valueOf(cause.getMessage());
                        String code = "unknown";
                        for (String known : new String[]{"SERVICE_NOT_AVAILABLE","FIS_AUTH_ERROR","MISSING_INSTANCEID_SERVICE",
                                "TOO_MANY_REGISTRATIONS","AUTHENTICATION_FAILED","INVALID_SENDER","PHONE_REGISTRATION_ERROR",
                                "INTERNAL_SERVER_ERROR","BAD_CONFIG","MISSING_SENDER_ID","TIMEOUT","UNAVAILABLE"}) {
                            if (detail.contains(known)) { code = known; break; }
                        }
                        reason += " " + cause.getClass().getSimpleName() + "/" + code;
                    }
                    android.util.Log.w("ClaudexPush","Token request failed: "+reason);
                    return;
                }
                if (!validToken(result.getResult())) return;
                String token = result.getResult();
                rememberToken(app, token);
                SERIAL.execute(() -> registerCurrent(app, token));
            });
        } catch (RuntimeException unavailable) {
            finishTokenRequest();
            android.util.Log.w("ClaudexPush", "Token synchronization unavailable");
        }
    }

    /** Call only after a committed actual peer change, passing the prior secret.
     * The old registration is revoked before the new registration is attempted.
     * The previous secret is held only by this bounded queued operation. */
    public static void pairingChanged(ClaudexApplication app, String previousSecret) {
        clearHealth(app);
        synchronized (STATE) {
            app.getSharedPreferences(STORE, MODE_PRIVATE).edit().remove("registered_owner")
                    .remove("registered_token").remove("registered_at").remove("attempt_at").apply();
        }
        SERIAL.execute(() -> {
            try {
                SharedPreferences store = app.getSharedPreferences(STORE, MODE_PRIVATE);
                String token = store.getString("token", "");
                if (previousSecret != null && validToken(token)) {
                    if (send(previousSecret, token, installation(store), false, false))
                        store.edit().remove("registered_owner").apply();
                }
            } catch (RuntimeException unavailable) {
                android.util.Log.w("ClaudexPush", "Prior registration unavailable");
            } finally {
                syncEnabled(app);
            }
        });
    }

    private static boolean validToken(String token) {
        return token != null && !token.isEmpty() && token.length() <= 4096;
    }

    private static void finishTokenRequest() { synchronized (STATE) { tokenRequest = false; } }

    private static String tokenHash(String token) { return ClaudexApplication.peerOwner(token); }

    private static void rememberToken(ClaudexApplication app, String token) {
        synchronized (STATE) {
            SharedPreferences store = app.getSharedPreferences(STORE, MODE_PRIVATE);
            if (!token.equals(store.getString("token", ""))) {
                store.edit().putString("token", token).remove("healthy_owner").remove("healthy_token")
                        .remove("healthy_at").remove("registered_token").remove("attempt_at")
                        .remove("register_attempt_owner").remove("register_attempt_token").remove("register_attempt_at").apply();
                android.util.Log.i("ClaudexPush", "Token changed; delivery proof cleared");
            }
        }
    }

    private static void clearHealth(ClaudexApplication app) {
        synchronized (STATE) {
            app.getSharedPreferences(STORE, MODE_PRIVATE).edit().remove("healthy_owner")
                    .remove("healthy_token").remove("healthy_at").remove("attempt_at")
                    .remove("register_attempt_owner").remove("register_attempt_token").remove("register_attempt_at").apply();
        }
    }

    private static boolean healthy(SharedPreferences store, String owner, String token, long now) {
        long at = store.getLong("healthy_at", 0);
        return !owner.isEmpty() && validToken(token) && owner.equals(store.getString("healthy_owner", ""))
                && tokenHash(token).equals(store.getString("healthy_token", ""))
                && at > 0 && now >= at && now - at < DAY + 2 * 60 * 60 * 1000L;
    }

    /** Local persisted proof only; this method never initializes Firebase or uses network. */
    public static boolean ready(ClaudexApplication app) {
        if (!app.feedRequested()) return false;
        String owner = app.nativePeerOwner();
        synchronized (STATE) {
            SharedPreferences store = app.getSharedPreferences(STORE, MODE_PRIVATE);
            return healthy(store, owner, store.getString("token", ""), System.currentTimeMillis());
        }
    }

    private static boolean markReady(ClaudexApplication app, String owner, String token) {
        if (!app.feedRequested() || !app.acceptsNoticeOwner(owner)) return false;
        synchronized (STATE) {
            SharedPreferences store = app.getSharedPreferences(STORE, MODE_PRIVATE);
            if (!token.equals(store.getString("token", ""))) return false;
            return store.edit().putString("healthy_owner", owner).putString("healthy_token", tokenHash(token))
                    .putLong("healthy_at", System.currentTimeMillis()).commit();
        }
    }

    /** Widget enable/update receivers should call this too; no networking here. */
    public static void scheduleMaintenance(ClaudexApplication app) {
        try {
            JobScheduler jobs = app.getSystemService(JobScheduler.class);
            if (jobs == null) return;
            if (!app.feedRequested()) {
                jobs.cancel(PERIODIC_JOB);
                jobs.cancel(WIDGET_JOB);
                return;
            }
            if (jobs.getPendingJob(PERIODIC_JOB) == null) {
                jobs.schedule(new JobInfo.Builder(PERIODIC_JOB, new ComponentName(app, Maintenance.class))
                        .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).setPersisted(true).setPeriodic(RETRY).build());
            }
        } catch (RuntimeException unavailable) {
            android.util.Log.w("ClaudexPush", "Maintenance scheduling unavailable");
        }
    }

    private static void queueWidget(ClaudexApplication app) {
        JobScheduler jobs = app.getSystemService(JobScheduler.class);
        if (jobs == null || jobs.getPendingJob(WIDGET_JOB) != null) return;
        jobs.schedule(new JobInfo.Builder(WIDGET_JOB, new ComponentName(app, Maintenance.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).setMinimumLatency(0).build());
    }

    public static final class Maintenance extends JobService {
        private final java.util.Set<JobParameters> active = java.util.concurrent.ConcurrentHashMap.newKeySet();
        @Override public boolean onStartJob(JobParameters parameters) {
            active.add(parameters);
            SERIAL.execute(() -> {
                try {
                    if (!active.contains(parameters)) return;
                    ClaudexApplication app = (ClaudexApplication)getApplication();
                    if (app.feedRequested() && !NoticeService.running) NoticeService.catchUp(app);
                    // The independent widget periodic job owns routine refreshes.
                    if (parameters.getJobId() == WIDGET_JOB && active.contains(parameters) && app.widgetInstalled())
                        com.riseon.cockdex.rust.NativeStatsWidgetV2.refreshSnapshotOnce(app);
                    if (active.contains(parameters)) syncEnabled(app);
                    android.util.Log.i("ClaudexPush", "Bounded widget maintenance attempted");
                } finally {
                    if (active.remove(parameters)) jobFinished(parameters, false);
                }
            });
            return true;
        }
        @Override public boolean onStopJob(JobParameters parameters) {
            active.remove(parameters);
            return false;
        }
    }

    private static synchronized String installation(SharedPreferences store) {
        String value = store.getString("installation", "");
        if (canonicalThread(value)) return value;
        value = UUID.randomUUID().toString();
        if (!store.edit().putString("installation", value).commit())
            throw new IllegalStateException("Installation persistence unavailable");
        return value;
    }

    private static void registerCurrent(ClaudexApplication app, String token) {
        try {
            boolean enabled = app.feedRequested(), widget = app.widgetInstalled();
            if (!enabled && !widget) return;
            String secret = app.nativeSavedPeer();
            String owner = ClaudexApplication.peerOwner(secret);
            if (!app.acceptsNoticeOwner(owner)) return;
            SharedPreferences store = app.getSharedPreferences(STORE, MODE_PRIVATE);
            String id = installation(store);
            if (!token.equals(store.getString("token", ""))) return;
            long now = System.currentTimeMillis();
            synchronized (STATE) {
                if (registrationMatches(app, store, owner, token)
                        && (!enabled || healthy(store, owner, token, now)) && now >= store.getLong("registered_at", 0)
                        && now - store.getLong("registered_at", 0) < DAY) return;
                long attempt = store.getLong("register_attempt_at", 0);
                if (owner.equals(store.getString("register_attempt_owner", ""))
                        && tokenHash(token).equals(store.getString("register_attempt_token", ""))
                        && enabled == store.getBoolean("register_attempt_feed", !enabled)
                        && widget == store.getBoolean("register_attempt_widget", !widget)
                        && now >= attempt && now - attempt < RETRY) return;
                store.edit().putString("register_attempt_owner", owner).putString("register_attempt_token", tokenHash(token))
                        .putBoolean("register_attempt_feed", enabled).putBoolean("register_attempt_widget", widget)
                        .putLong("register_attempt_at", now).apply();
            }
            if (!send(secret, token, id, enabled, widget)) {
                android.util.Log.w("ClaudexPush", "Paired server registration unavailable");
                return;
            }
            android.util.Log.i("ClaudexPush", "Paired server registration accepted");
            // A concurrent opt-out or re-pair must not leave this token active.
            if (enabled != app.feedRequested() || widget != app.widgetInstalled()
                    || !app.acceptsNoticeOwner(owner) || !token.equals(store.getString("token", ""))) {
                send(secret, token, id, false, false);
                // Repair immediately, without the previous flag-state retry throttle.
                clearHealth(app);
                syncEnabled(app);
                return;
            }
            store.edit().putString("registered_owner", owner).putString("registered_token", tokenHash(token))
                    .putBoolean("registered_feed", enabled).putBoolean("registered_widget", widget)
                    .putLong("registered_at", System.currentTimeMillis()).apply();
        } catch (Exception | LinkageError unavailable) {
            android.util.Log.w("ClaudexPush", "Registration unavailable");
        }
    }

    private static void unregisterCurrent(ClaudexApplication app) {
        try {
            if (app.feedRequested() || app.widgetInstalled()) return; // A later opt-in supersedes this request.
            SharedPreferences store = app.getSharedPreferences(STORE, MODE_PRIVATE);
            if (store.getString("registered_owner", "").isEmpty()) return;
            String secret = app.nativeSavedPeer(), token = store.getString("token", "");
            if (secret != null && validToken(token)
                    && send(secret, token, installation(store), false, false)) {
                store.edit().remove("registered_owner").remove("registered_token").remove("registered_at")
                        .remove("registered_feed").remove("registered_widget").remove("attempt_at")
                        .remove("register_attempt_owner").remove("register_attempt_token").remove("register_attempt_at").apply();
                // Re-adding a widget during the bounded revoke may have observed
                // the former registration and skipped its own send. Repair it now.
                if (app.feedRequested() || app.widgetInstalled()) syncEnabled(app);
            }
        } catch (Exception | LinkageError unavailable) {
            android.util.Log.w("ClaudexPush", "Unregistration unavailable");
        }
    }

    private static boolean registrationMatches(ClaudexApplication app, SharedPreferences store, String owner, String token) {
        return !owner.isEmpty() && owner.equals(store.getString("registered_owner", ""))
                && validToken(token) && tokenHash(token).equals(store.getString("registered_token", ""))
                && store.contains("registered_feed") && store.contains("registered_widget")
                && app.feedRequested() == store.getBoolean("registered_feed", false)
                && app.widgetInstalled() == store.getBoolean("registered_widget", false);
    }

    private static boolean send(String secret, String token, String installation, boolean enabled, boolean widget) {
        try {
            System.loadLibrary("claudex_native_ui");
            String raw = register(secret, token, installation, enabled, widget);
            return raw != null && new JSONObject(raw).optBoolean("ok", false);
        } catch (Exception | LinkageError unavailable) { return false; }
    }
}
