package com.riseon.cockdex;

import android.app.Application;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.pm.ShortcutInfo;
import android.content.pm.ShortcutManager;
import android.media.AudioAttributes;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapRegionDecoder;
import android.graphics.Rect;
import android.graphics.drawable.Icon;
import android.media.MediaMetadataRetriever;
import android.content.ComponentName;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import android.util.Base64;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

// NativeActivity uses this only on upgrade. Keep the old key in AndroidKeyStore.
public final class ClaudexApplication extends Application {
    private static final String PAIR_PREFS = "native-cockdex-pairing-v1";
    private static final String PAIR_ALIAS = "cockdex.native.pair.v1";
    private static final String PREFS = "native-cockdex-notifications-v2";
    private static final String WORKER_CHANNEL = "claudex.worker.failure";
    private static final String COMPLETED_CHANNEL = "cockdex.completed.v2";
    private static final String QUESTION_CHANNEL = "cockdex.question.v2";
    private static final String SILENT_CHANNEL = "cockdex.silent.v2";
    private static final String SOUND_AUTHORITY = "com.riseon.cockdex.sounds";
    private static final int REQUEST_NOTIFICATIONS = 0x434E;
    private static final String BUBBLE_PREFS = "native-cockdex-bubbles-v1";
    private final Object noticeLock = new Object();
    private int pairingGeneration;
    private volatile String pairingOwner = "";
    private final java.util.LinkedHashMap<String,java.util.ArrayDeque<Long>> unmatchedAlerts =
            new java.util.LinkedHashMap<>();
    // What each transport last said, by transition: a push can come minutes late.
    private final java.util.LinkedHashMap<String,String> lastAlerts = new java.util.LinkedHashMap<>();
    // A foreground question waits for the richer feed preview. Resolution can
    // arrive first; retain callbacks so it cannot resurrect that old question.
    private final java.util.HashMap<String,java.util.ArrayList<Runnable>> pendingQuestions =
            new java.util.HashMap<>();
    private final java.util.HashMap<String,Runnable> pendingForeground = new java.util.HashMap<>();
    private static native String noticePreview(String secret, String session, boolean question, int updatedEpoch);
    private final Handler main = new Handler(Looper.getMainLooper());
    private static native boolean nativeNetworkChanged(String secret);
    private android.net.ConnectivityManager.NetworkCallback defaultNetworkCallback;
    private final java.util.concurrent.ExecutorService routeWorker =
            java.util.concurrent.Executors.newSingleThreadExecutor();
    private final java.util.concurrent.atomic.AtomicBoolean routeRefreshPending =
            new java.util.concurrent.atomic.AtomicBoolean();
    private final java.util.concurrent.atomic.AtomicBoolean routeRefreshRunning =
            new java.util.concurrent.atomic.AtomicBoolean();
    private final Runnable deliverRouteRefresh = () -> {
        routeRefreshPending.set(true);
        if (!routeRefreshRunning.compareAndSet(false, true)) return;
        routeWorker.execute(() -> {
            try {
                do {
                    routeRefreshPending.set(false);
                    final int generation;
                    final String owner;
                    synchronized (noticeLock) {
                        generation = pairingGeneration;
                        owner = pairingOwner;
                    }
                    if (owner.isEmpty()) continue;
                    try {
                        String secret = nativeSavedPeer();
                        synchronized (noticeLock) {
                            if (generation != pairingGeneration || !acceptsNoticeOwner(owner) ||
                                    !owner.equals(peerOwner(secret))) continue;
                        }
                        System.loadLibrary("claudex_native_ui");
                        nativeNetworkChanged(secret);
                    } catch (Exception | LinkageError unavailable) {
                        // A network hint is best effort; never reconnect or replay an RPC here.
                        android.util.Log.w("ClaudexRoute", "Native route hint unavailable");
                    }
                } while (routeRefreshPending.get());
            } finally {
                routeRefreshRunning.set(false);
                if (routeRefreshPending.get()) main.post(this::retryRouteRefresh);
            }
        });
    };
    private void retryRouteRefresh() { deliverRouteRefresh.run(); }

    private void queueRouteRefresh() {
        main.removeCallbacks(deliverRouteRefresh);
        main.postDelayed(deliverRouteRefresh, 400L);
    }

    private static String routeCapabilities(android.net.NetworkCapabilities value) {
        if (value == null) return "";
        return value.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_VALIDATED) + ":" +
                value.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_INTERNET) + ":" +
                value.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL) + ":" +
                value.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI) + ":" +
                value.hasTransport(android.net.NetworkCapabilities.TRANSPORT_CELLULAR) + ":" +
                value.hasTransport(android.net.NetworkCapabilities.TRANSPORT_ETHERNET) + ":" +
                value.hasTransport(android.net.NetworkCapabilities.TRANSPORT_VPN);
    }

    private void startDefaultNetworkMonitor() {
        if (defaultNetworkCallback != null) return;
        try {
            android.net.ConnectivityManager manager = getSystemService(android.net.ConnectivityManager.class);
            if (manager == null) return;
            final android.net.Network initial = manager.getActiveNetwork();
            defaultNetworkCallback = new android.net.ConnectivityManager.NetworkCallback() {
                private android.net.Network current = initial;
                private boolean observed = initial != null;
                private String links;
                private String capabilities;
                @Override public void onAvailable(android.net.Network network) {
                    main.post(() -> {
                        if (!observed) { observed = true; current = network; return; }
                        if (network.equals(current)) return;
                        current = network; links = null; capabilities = null;
                        queueRouteRefresh();
                    });
                }
                @Override public void onLost(android.net.Network network) {
                    main.post(() -> {
                        if (!network.equals(current)) return;
                        current = null; links = null; capabilities = null;
                        queueRouteRefresh();
                    });
                }
                @Override public void onLinkPropertiesChanged(android.net.Network network,
                        android.net.LinkProperties value) {
                    final String next = value.toString();
                    main.post(() -> {
                        if (!network.equals(current)) return;
                        boolean changed = links != null && !links.equals(next);
                        links = next;
                        if (changed) queueRouteRefresh();
                    });
                }
                @Override public void onCapabilitiesChanged(android.net.Network network,
                        android.net.NetworkCapabilities value) {
                    final String next = routeCapabilities(value);
                    main.post(() -> {
                        if (!network.equals(current)) return;
                        boolean changed = capabilities != null && !capabilities.equals(next);
                        capabilities = next;
                        if (changed) queueRouteRefresh();
                    });
                }
            };
            manager.registerDefaultNetworkCallback(defaultNetworkCallback);
        } catch (RuntimeException unavailable) {
            defaultNetworkCallback = null;
            android.util.Log.w("ClaudexRoute", "Default network monitor unavailable");
        }
    }

    private String pendingNoticeThread = "";
    private String pendingPairingCode = "";

    /**
     * Return true only for a regular file below Claudex's private storage.
     * Media paths come from draft attachments, so external/content paths are
     * deliberately rejected rather than granting the viewer a filesystem URI.
     */
    boolean isInternalMediaPath(String path) {
        if (path == null || path.trim().isEmpty()) return false;
        try {
            File candidate = new File(path).getCanonicalFile();
            if (!candidate.isFile()) return false;
            File[] roots = new File[] { getFilesDir(), getCacheDir(), getNoBackupFilesDir() };
            for (File root : roots) {
                File canonicalRoot = root.getCanonicalFile();
                String prefix = canonicalRoot.getPath() + File.separator;
                if (candidate.getPath().startsWith(prefix)) return true;
            }
        } catch (IOException ignored) {
            // Invalid or disappearing draft paths are simply unavailable.
        }
        return false;
    }

    private static int boundedEdge(int maxEdge) {
        return Math.max(64, Math.min(2048, maxEdge <= 0 ? 512 : maxEdge));
    }

    private static Bitmap scaleToEdge(Bitmap source, int maxEdge) {
        if (source == null) return null;
        int width = source.getWidth();
        int height = source.getHeight();
        int largest = Math.max(width, height);
        if (largest <= maxEdge) return source;
        float scale = (float) maxEdge / (float) largest;
        int scaledWidth = Math.max(1, Math.round(width * scale));
        int scaledHeight = Math.max(1, Math.round(height * scale));
        Bitmap scaled = Bitmap.createScaledBitmap(source, scaledWidth, scaledHeight, true);
        if (scaled != source) source.recycle();
        return scaled;
    }

    /** Width, height, then the pixels as they are: packing a picture only to
     *  unpack it again a moment later took longer than reading it. */
    private static byte[] pixels(Bitmap bitmap) {
        if (bitmap == null) return null;
        try {
            if (bitmap.getConfig() != Bitmap.Config.ARGB_8888) {
                Bitmap plain = bitmap.copy(Bitmap.Config.ARGB_8888, false);
                bitmap.recycle();
                bitmap = plain;
                if (bitmap == null) return null;
            }
            java.nio.ByteBuffer out = java.nio.ByteBuffer.allocate(8 + bitmap.getWidth() * bitmap.getHeight() * 4);
            out.putInt(bitmap.getWidth()).putInt(bitmap.getHeight());
            bitmap.copyPixelsToBuffer(out);
            return out.array();
        } finally {
            if (bitmap != null) bitmap.recycle();
        }
    }

    /**
     * Decode one bounded image preview or one bounded video frame. The
     * returned bytes are its size and pixels, safe to pass across JNI.
     * Only app-private files (including draft files) are accepted.
     */
    public byte[] mediaThumbnail(String path, boolean video, int maxEdge) {
        if (!isInternalMediaPath(path)) return null;
        int edge = boundedEdge(maxEdge);
        Bitmap bitmap = null;
        MediaMetadataRetriever retriever = null;
        try {
            if (video) {
                retriever = new MediaMetadataRetriever();
                retriever.setDataSource(path);
                String durationText = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION);
                long duration = 0L;
                try { if (durationText != null) duration = Long.parseLong(durationText); } catch (NumberFormatException ignored) { }
                long atMs = duration > 0L ? Math.min(1000L, Math.max(0L, duration / 2L)) : 0L;
                if (Build.VERSION.SDK_INT >= 27) {
                    // Ask the platform decoder for a bounded frame so a 4K/8K
                    // draft cannot allocate its full source dimensions first.
                    bitmap = retriever.getScaledFrameAtTime(atMs * 1000L,
                            MediaMetadataRetriever.OPTION_CLOSEST_SYNC, edge, edge);
                } else {
                    bitmap = retriever.getFrameAtTime(atMs * 1000L, MediaMetadataRetriever.OPTION_CLOSEST_SYNC);
                }
            } else {
                BitmapFactory.Options bounds = new BitmapFactory.Options();
                bounds.inJustDecodeBounds = true;
                BitmapFactory.decodeFile(path, bounds);
                if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null;
                int sample = 1;
                while (Math.max(bounds.outWidth / sample, bounds.outHeight / sample) > edge * 2 && sample < 32) sample *= 2;
                BitmapFactory.Options options = new BitmapFactory.Options();
                options.inSampleSize = sample;
                options.inPreferredConfig = Bitmap.Config.ARGB_8888;
                bitmap = BitmapFactory.decodeFile(path, options);
            }
            bitmap = scaleToEdge(bitmap, edge);
            return pixels(bitmap);
        } catch (RuntimeException ignored) {
            if (bitmap != null && !bitmap.isRecycled()) bitmap.recycle();
            return null;
        } finally {
            if (retriever != null) {
                try { retriever.release(); } catch (IOException | RuntimeException ignored) { }
            }
        }
    }

    // Square chat/draft tiles are a separate path: full-screen previews above
    // retain their original aspect ratio and decoder limits. Decode a centered
    // region before resizing, so a wide source does not lose its short-side
    // detail in a longest-edge thumbnail subsequently enlarged by image-fit.
    public byte[] mediaTileThumbnail(String path, boolean video, int physicalEdge) {
        if (!isInternalMediaPath(path)) return null;
        int edge = Math.max(1, Math.min(768, physicalEdge));
        Bitmap bitmap = null;
        BitmapRegionDecoder region = null;
        MediaMetadataRetriever retriever = null;
        try {
            if (video) {
                retriever = new MediaMetadataRetriever();
                retriever.setDataSource(path);
                int width = Integer.parseInt(retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH));
                int height = Integer.parseInt(retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT));
                if (width <= 0 || height <= 0 || width > 16384 || height > 16384) return null;
                String durationText = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION);
                long duration = 0L;
                try { if (durationText != null) duration = Long.parseLong(durationText); } catch (NumberFormatException ignored) { }
                long atMs = duration > 0L ? Math.min(1000L, Math.max(0L, duration / 2L)) : 0L;
                if (Build.VERSION.SDK_INT >= 27) {
                    // Preserve enough SHORT-side pixels for the center crop,
                    // with explicit frame allocation bounds even for panoramas.
                    double scale = Math.min(1.0, (edge * 2.0) / Math.min(width, height));
                    scale = Math.min(scale, 4096.0 / Math.max(width, height));
                    scale = Math.min(scale, Math.sqrt((8.0 * 1024 * 1024) / ((double) width * height)));
                    int decodeWidth = Math.max(1, (int) Math.floor(width * scale));
                    int decodeHeight = Math.max(1, (int) Math.floor(height * scale));
                    bitmap = retriever.getScaledFrameAtTime(atMs * 1000L,
                            MediaMetadataRetriever.OPTION_CLOSEST_SYNC, decodeWidth, decodeHeight);
                } else {
                    // API26 has no bounded frame decode; reject oversized
                    // sources instead of allocating an unbounded full frame.
                    if ((long) width * height > 8L * 1024 * 1024) return null;
                    bitmap = retriever.getFrameAtTime(atMs * 1000L, MediaMetadataRetriever.OPTION_CLOSEST_SYNC);
                }
                if (bitmap == null) return null;
                int side = Math.min(bitmap.getWidth(), bitmap.getHeight());
                Bitmap crop = Bitmap.createBitmap(bitmap, (bitmap.getWidth() - side) / 2,
                        (bitmap.getHeight() - side) / 2, side, side);
                if (crop != bitmap) bitmap.recycle();
                bitmap = crop;
            } else {
                BitmapFactory.Options bounds = new BitmapFactory.Options();
                bounds.inJustDecodeBounds = true;
                BitmapFactory.decodeFile(path, bounds);
                if (bounds.outWidth <= 0 || bounds.outHeight <= 0 ||
                        bounds.outWidth > 16384 || bounds.outHeight > 16384) return null;
                int side = Math.min(bounds.outWidth, bounds.outHeight);
                int sample = 1;
                while (side / sample > edge * 2) sample *= 2;
                BitmapFactory.Options options = new BitmapFactory.Options();
                options.inSampleSize = sample;
                options.inPreferredConfig = Bitmap.Config.ARGB_8888;
                // Region decoding is supported for PNG/JPEG/WebP. GIF has no
                // region decoder; permit a bounded first-frame decode only.
                if ("image/gif".equals(bounds.outMimeType)) {
                    if ((long) ((bounds.outWidth + sample - 1) / sample) *
                            ((bounds.outHeight + sample - 1) / sample) > 8L * 1024 * 1024) return null;
                    bitmap = BitmapFactory.decodeFile(path, options);
                    if (bitmap == null) return null;
                    side = Math.min(bitmap.getWidth(), bitmap.getHeight());
                    Bitmap crop = Bitmap.createBitmap(bitmap, (bitmap.getWidth() - side) / 2,
                            (bitmap.getHeight() - side) / 2, side, side);
                    if (crop != bitmap) bitmap.recycle();
                    bitmap = crop;
                } else {
                    region = BitmapRegionDecoder.newInstance(path, false);
                    if (region == null) return null;
                    int left = (bounds.outWidth - side) / 2;
                    int top = (bounds.outHeight - side) / 2;
                    bitmap = region.decodeRegion(new Rect(left, top, left + side, top + side), options);
                }
            }
            if (bitmap == null) return null;
            // Progressive filtered reduction is antialiased before the Slint
            // software backend receives the exact physical-pixel square.
            while (bitmap.getWidth() / 2 >= edge && bitmap.getWidth() > edge) {
                int nextEdge = Math.max(edge, bitmap.getWidth() / 2);
                Bitmap next = Bitmap.createScaledBitmap(bitmap, nextEdge, nextEdge, true);
                if (next != bitmap) bitmap.recycle();
                bitmap = next;
            }
            if (bitmap.getWidth() != edge || bitmap.getHeight() != edge) {
                Bitmap next = Bitmap.createScaledBitmap(bitmap, edge, edge, true);
                if (next != bitmap) bitmap.recycle();
                bitmap = next;
            }
            Bitmap output = bitmap;
            bitmap = null; // pixels owns and recycles the output bitmap.
            return pixels(output);
        } catch (RuntimeException | IOException ignored) {
            return null;
        } finally {
            if (bitmap != null && !bitmap.isRecycled()) bitmap.recycle();
            if (region != null) region.recycle();
            if (retriever != null) {
                try { retriever.release(); } catch (IOException | RuntimeException ignored) { }
            }
        }
    }

    /** Open the native video viewer for one app-private draft/media file. */
    public void playVideo(final Activity activity, final String path) {
        if (activity == null || activity.isFinishing() || !isInternalMediaPath(path)) return;
        Runnable open = new Runnable() {
            @Override public void run() {
                if (activity.isFinishing() || (android.os.Build.VERSION.SDK_INT >= 17 && activity.isDestroyed())) return;
                Intent intent = new Intent(activity, NativeMediaActivity.class).putExtra(NativeMediaActivity.EXTRA_PATH, path);
                activity.startActivity(intent);
            }
        };
        if (Looper.myLooper() == Looper.getMainLooper()) open.run(); else main.post(open);
    }

    @Override public void onCreate() {
        super.onCreate();
        try { pairingOwner = peerOwner(nativeSavedPeer()); }
        catch (Exception unavailable) { pairingOwner = ""; }
        // A bubble only draws. The app's own process keeps the rest.
        if (inBubble()) return;
        // Long-lived shortcuts survive APK updates. Refresh metadata in place;
        // never recreate/open a conversation or alert merely because of update.
        NativeBubbleBridge.refreshAllAvatars(this);
        SharedPreferences prefs=getSharedPreferences(PREFS,MODE_PRIVATE);
        if(!prefs.contains("imported")){
            SharedPreferences old=getSharedPreferences("native-notifications-v1",MODE_PRIVATE);
            SharedPreferences.Editor edit=prefs.edit();
            for(String k:new String[]{"enabled","questions","completions","background","muted"}){
                if(old.contains(k) && !prefs.contains(k))edit.putBoolean(k,old.getBoolean(k,true));
            }
            edit.putBoolean("imported",true).apply();
        }
        startDefaultNetworkMonitor();
        syncPush(null, false);
        // The app keeps the figures but leaves the widget alone while it covers it.
        registerActivityLifecycleCallbacks(new ActivityLifecycleCallbacks() {
            @Override public void onActivityPaused(android.app.Activity activity) {
                if (activity instanceof android.app.NativeActivity && widgetInstalled())
                    sendBroadcast(new Intent("com.riseon.cockdex.UPDATE_STATS").setPackage(getPackageName()));
            }
            @Override public void onActivityCreated(android.app.Activity a, android.os.Bundle b) {}
            @Override public void onActivityStarted(android.app.Activity a) {}
            @Override public void onActivityResumed(android.app.Activity a) { front = new java.lang.ref.WeakReference<>(a); }
            @Override public void onActivityStopped(android.app.Activity a) {}
            @Override public void onActivitySaveInstanceState(android.app.Activity a, android.os.Bundle b) {}
            @Override public void onActivityDestroyed(android.app.Activity a) {}
        });
    }

    // Keep the offline/native-only build usable without any Firebase classes.
    private volatile Boolean pushOptIn;
    private volatile Boolean pushWidget;
    private static final Class<?> PUSH = pushClass();
    private static Class<?> pushClass() {
        try { return Class.forName("com.riseon.cockdex.NativePushService"); }
        catch (ClassNotFoundException | LinkageError absent) { return null; }
    }
    private synchronized void syncPush(String prior, boolean changed) {
        com.riseon.cockdex.rust.NativeStatsWidgetV2.scheduleMaintenance(this);
        if (PUSH == null) return;
        boolean enabled = feedRequested();
        boolean widget = widgetInstalled();
        if (!changed && pushOptIn != null && pushOptIn == enabled
                && pushWidget != null && pushWidget == widget) return;
        try {
            if (changed) PUSH.getMethod("pairingChanged", ClaudexApplication.class, String.class).invoke(null, this, prior);
            else PUSH.getMethod("syncEnabled", ClaudexApplication.class).invoke(null, this);
            pushOptIn = enabled;
            pushWidget = widget;
        } catch (ReflectiveOperationException | LinkageError unavailable) {
            android.util.Log.w("ClaudexPush", "Push hook unavailable");
        }
    }
    public void maintainWidget() {
        syncPush(null, false);
    }
    /** Explicit launcher widget placement is independent of notice permission/opt-in. */
    public boolean widgetInstalled() {
        return android.appwidget.AppWidgetManager.getInstance(this).getAppWidgetIds(
                new android.content.ComponentName(this, com.riseon.cockdex.rust.NativeStatsWidgetV2.class)).length != 0;
    }
    /** Periodic retry/renewal hook, including widget-only clients without a foreground activity. */
    public void renewWidgetPush() {
        if (PUSH == null) return;
        try { PUSH.getMethod("syncEnabled", ClaudexApplication.class).invoke(null, this); }
        catch (ReflectiveOperationException | LinkageError unavailable) {
            android.util.Log.w("ClaudexPush", "Widget registration renewal unavailable");
        }
    }
    boolean pushReady() {
        if (PUSH == null || !feedRequested()) return false;
        try { return Boolean.TRUE.equals(PUSH.getMethod("ready",ClaudexApplication.class).invoke(null,this)); }
        catch (ReflectiveOperationException | LinkageError unavailable) { return false; }
    }

    public boolean feedRequested(){
        SharedPreferences p=getSharedPreferences(PREFS,MODE_PRIVATE);
        return p.getBoolean("enabled",true) && p.getBoolean("background",true) &&
               notificationsAllowed() && getSharedPreferences(PAIR_PREFS,MODE_PRIVATE).contains("token");
    }
    /** One authoritative notification mask. Sources: Desktop=1, CLI=2, Agent=4.
     * Switched off: questions=8, completions=16, sound=32. */
    public int noticeSources(int value) {
        synchronized (noticeLock) {
            SharedPreferences prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
            if (value >= 0 && value <= 63 && !prefs.edit().putInt("notice_sources", value & 7)
                    .putBoolean("questions", (value & 8) == 0).putBoolean("completions", (value & 16) == 0)
                    .putBoolean("muted", (value & 32) != 0).commit())
                throw new IllegalStateException("Unable to save notification sources");
            return (prefs.getInt("notice_sources", 1) & 7) | (prefs.getBoolean("questions", true) ? 0 : 8)
                    | (prefs.getBoolean("completions", true) ? 0 : 16) | (prefs.getBoolean("muted", false) ? 32 : 0);
        }
    }

    private static int noticeSourceBit(String kind) {
        if ("Desktop".equals(kind) || "Claude".equals(kind)) return 1;
        if ("CLI".equals(kind) || "Claude CLI".equals(kind)) return 2;
        if ("Agent".equals(kind)) return 4;
        return 0;
    }

    /** Cache only authenticated final inventory types, scoped to the paired host.
     * Missing legacy event metadata may use this cache, never a Desktop guess. */
    public void cacheNoticeSources(String owner, String raw) {
        if (!acceptsNoticeOwner(owner) || raw == null || raw.length() > 2100000) return;
        try {
            org.json.JSONArray rows = new org.json.JSONArray(raw);
            if (rows.length() > 10000) return;
            java.util.ArrayList<String> changedBrands = new java.util.ArrayList<>();
            synchronized (noticeLock) {
                if (!acceptsNoticeOwner(owner)) return;
                SharedPreferences store = getSharedPreferences("native-cockdex-notice-source-cache-v1", MODE_PRIVATE);
                SharedPreferences.Editor edit = store.edit();
                if (!owner.equals(store.getString("owner", ""))) edit.clear().putString("owner", owner);
                for (int i=0; i<rows.length(); i++) {
                    org.json.JSONObject row = rows.optJSONObject(i);
                    if (row == null) continue;
                    String thread = canonicalSession(row.optString("id"));
                    int source = noticeSourceBit(row.optString("kind"));
                    if (thread != null) { if (source != 0) edit.putInt(thread, source); else edit.remove(thread); }
                    String brand = row.has("app_owner") ? row.optString("app_owner") : ConversationBrand.fromKind(row.optString("kind"));
                    if (thread != null && (row.has("app_owner") || !brand.isEmpty()) && ConversationBrand.remember(this, owner, thread, brand))
                        changedBrands.add(thread);
                }
                edit.apply();
            }
            for (String thread : changedBrands) NativeBubbleBridge.refreshAvatar(this, thread);
        } catch (org.json.JSONException invalid) { /* Retain last authenticated inventory. */ }
    }

    private boolean noticeSourceAllowed(String owner, String thread, String kind) {
        int bit = noticeSourceBit(kind);
        // An explicitly invalid source is not permission to consult older data.
        if (bit == 0 && (kind == null || kind.isEmpty())) {
            SharedPreferences store = getSharedPreferences("native-cockdex-notice-source-cache-v1", MODE_PRIVATE);
            if (thread != null && owner.equals(store.getString("owner", ""))) bit = store.getInt(thread, 0);
            if (bit == 0 && thread != null) {
                // Compatibility with a previous native build that persisted
                // the authenticated inventory before this type cache existed.
                File file = new File(getFilesDir(), "cockdex-sessions.json");
                if (file.isFile() && file.length() <= 2100000) try (java.io.FileInputStream input = new java.io.FileInputStream(file)) {
                    ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                    byte[] buffer = new byte[4096]; int count;
                    while ((count = input.read(buffer)) != -1) {
                        if (bytes.size() + count > 2100000) return false;
                        bytes.write(buffer, 0, count);
                    }
                    org.json.JSONObject snapshot = new org.json.JSONObject(new String(bytes.toByteArray(), StandardCharsets.UTF_8));
                    org.json.JSONArray rows = snapshot.optJSONArray("chats");
                    if (owner.equals(snapshot.optString("owner")) && rows != null) {
                        cacheNoticeSources(owner, rows.toString());
                        bit = store.getInt(thread, 0);
                    }
                } catch (IOException | org.json.JSONException unavailable) { /* Unknown stays suppressed. */ }
            }
        }
        return bit != 0 && (noticeSources(-1) & bit) != 0;
    }

    public void disableBackground(){resetCursor();getSharedPreferences(PREFS,MODE_PRIVATE).edit().putBoolean("background",false).apply();syncPush(null,false);}
    private void resetCursor(){getSharedPreferences("cockdex-feed-v1",MODE_PRIVATE).edit().remove("cursor").apply();}
    private long lastAttempt;
    public int feedSettings(Activity activity,int master,int background){
        SharedPreferences p=getSharedPreferences(PREFS,MODE_PRIVATE);
        if(master>=0 || background>=0){
            SharedPreferences.Editor edit=p.edit();
            if(master>=0)edit.putBoolean("enabled",master==1);
            if(background>=0)edit.putBoolean("background",background==1);
            edit.apply();
            if(master==0 || background==0)resetCursor();
            lastAttempt=0;
        }
        syncPush(null,false);
        boolean push = pushReady();
        if(!feedRequested() || push){
            if(NoticeService.running)stopService(new Intent(this,NoticeService.class));
        }else if(!NoticeService.running && activity.hasWindowFocus() &&
                (lastAttempt==0 || android.os.SystemClock.elapsedRealtime()-lastAttempt>30000)){
            lastAttempt=android.os.SystemClock.elapsedRealtime();
            try{startForegroundService(new Intent(this,NoticeService.class));}
            catch(RuntimeException unavailable){android.util.Log.w("ClaudexFeed","Start denied");}
        }
        return (p.getBoolean("enabled",true)?1:0)|(p.getBoolean("background",true)?2:0)|((NoticeService.running || push)?4:0)|(push?8:0);
    }

    public void openPairingScanner(Activity activity) {
        main.post(() -> com.riseon.cockdex.rust.NativeQrBridge.open(activity));
    }

    public String savedPeer() {
        try {
            // Activity.getPreferences uses getLocalClassName() relative to the package.
            android.content.SharedPreferences prefs = getSharedPreferences("rust.MainActivity", MODE_PRIVATE);
            if (prefs.getString("address", "").isEmpty()) return null;
            String[] parts = prefs.getString("token", "").split("\\.");
            if (parts.length != 2) return null;
            KeyStore store = KeyStore.getInstance("AndroidKeyStore");
            store.load(null);
            java.security.Key key = store.getKey("cockdex.rust.pair.v1", null);
            if (key == null) return null;
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, Base64.decode(parts[0], Base64.NO_WRAP)));
            return new String(cipher.doFinal(Base64.decode(parts[1], Base64.NO_WRAP)), StandardCharsets.UTF_8);
        } catch (Exception ignored) {
            return null;
        }
    }

    private SecretKey nativePairKey(boolean create) throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (store.containsAlias(PAIR_ALIAS)) return (SecretKey) store.getKey(PAIR_ALIAS, null);
        if (!create) throw new IllegalStateException("Không đọc được khóa ghép nối native");
        KeyGenerator generator = KeyGenerator.getInstance("AES", "AndroidKeyStore");
        generator.init(new KeyGenParameterSpec.Builder(PAIR_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
        return generator.generateKey();
    }

    /** Absence is distinct from unreadable ciphertext: never fall back to an older host. */
    public synchronized String nativeSavedPeer() throws Exception {
        SharedPreferences prefs = getSharedPreferences(PAIR_PREFS, MODE_PRIVATE);
        if (!prefs.contains("token")) return null;
        String[] parts = prefs.getString("token", "").split("\\.");
        if (parts.length != 2) throw new IllegalStateException("Ghép nối native không hợp lệ");
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, nativePairKey(false),
                new GCMParameterSpec(128, Base64.decode(parts[0], Base64.NO_WRAP)));
        return new String(cipher.doFinal(Base64.decode(parts[1], Base64.NO_WRAP)), StandardCharsets.UTF_8);
    }

    /** Commit and decrypt-readback before Rust removes an earlier plaintext file. */
    public synchronized String saveNativePeer(String secret) throws Exception {
        if (secret == null || secret.isEmpty() || secret.length() > 4096)
            throw new IllegalArgumentException("Khóa ghép nối native không hợp lệ");
        SharedPreferences prefs = getSharedPreferences(PAIR_PREFS, MODE_PRIVATE);
        String previous = prefs.getString("token", null);
        String previousSecret = null;
        try { previousSecret = nativeSavedPeer(); } catch (Exception unreadable) { /* Replace only after verified commit. */ }
        boolean changed = !secret.equals(previousSecret);
        String restored;
        try {
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, nativePairKey(true));
            String token = Base64.encodeToString(cipher.getIV(), Base64.NO_WRAP) + "."
                    + Base64.encodeToString(cipher.doFinal(secret.getBytes(StandardCharsets.UTF_8)), Base64.NO_WRAP);
            if (!prefs.edit().putString("token", token).commit()) throw new IllegalStateException();
            restored = nativeSavedPeer();
            if (!secret.equals(restored)) throw new IllegalStateException();
        } catch (Exception failure) {
            SharedPreferences.Editor restore = prefs.edit();
            if (previous == null) restore.remove("token"); else restore.putString("token", previous);
            restore.commit();
            throw new IllegalStateException("Không lưu được ghép nối native", failure);
        }
        if (changed) synchronized (noticeLock) {
            pairingOwner = peerOwner(secret);
            pairingGeneration++;
            unmatchedAlerts.clear();
            lastAlerts.clear();
            for (String session : new java.util.ArrayList<>(pendingQuestions.keySet()))
                cancelPendingQuestions(session);
            pendingNoticeThread = "";
            SharedPreferences notifications = getSharedPreferences(PREFS, MODE_PRIVATE);
            SharedPreferences.Editor reset = notifications.edit()
                    .remove("pending_click").remove("pending_click_at").remove("pending_click_owner");
            for (String key : notifications.getAll().keySet())
                if (key.startsWith("target.") || key.startsWith("targetOwner.")) reset.remove(key);
            reset.commit();
            getSharedPreferences(BUBBLE_PREFS, MODE_PRIVATE).edit().clear().commit();
            clearBubbleShortcuts();
            for (String name : new String[]{"cockdex-stats.json", "cockdex-sessions.json", "cockdex-native-notice-tokens.json"})
                new File(getFilesDir(), name).delete();
            try {
                NotificationManager manager = getSystemService(NotificationManager.class);
                if (manager != null) for (android.service.notification.StatusBarNotification notice : manager.getActiveNotifications())
                    if (notice.getTag() != null && (notice.getTag().startsWith("cockdex-question-") || notice.getTag().startsWith("cockdex-completed-") || notice.getTag().startsWith("cockdex-worker_failure-") || notice.getTag().equals(LIST_TAG) || notice.getTag().equals(CHAT_SUMMARY)))
                        manager.cancel(notice.getTag(), notice.getId());
            } catch (RuntimeException unavailable) { /* Owner checks still reject old destinations. */ }
        }
        if (changed) try {
            sendBroadcast(new Intent("com.riseon.cockdex.UPDATE_STATS").setPackage(getPackageName()));
        } catch (RuntimeException unavailable) { /* Next launcher refresh validates the owner. */ }
        if (changed) syncPush(previousSecret,true);
        return restored;
    }

    /**
     * Post one privacy-preserving task/question notification.  The caller is
     * expected to report transitions only; this method also de-duplicates an
     * id/kind pair so a reconnect cannot produce a second alert.
     */
    public void notifySession(String id, String title, String body, boolean question, int updatedEpoch) {
        final String owner = nativePeerOwner();
        final String session = noticeSession(id, null);
        if (!question && session != null) clearQuestion(session);
        if (id == null || id.trim().isEmpty() || id.trim().length() > 512 ||
                !noticeSourceAllowed(owner, session, null)) return;
        final String event = (question ? "question." : "completed.") + id.trim();
        synchronized (noticeLock) {
            if (pendingForeground.containsKey(event)) return;
            final int generation = pairingGeneration;
            final boolean feed = NoticeService.receiving() || pushReady();
            final long deadline = android.os.SystemClock.elapsedRealtime() + (feed ? 33000L : 2000L);
            Runnable fallback = new Runnable() {
                private boolean started;
                private String preview;
                private void remove() {
                    if (pendingForeground.get(event) == this) pendingForeground.remove(event);
                    main.removeCallbacks(this);
                    if (question && session != null) {
                        java.util.ArrayList<Runnable> callbacks = pendingQuestions.get(session);
                        if (callbacks != null) {
                            callbacks.remove(this);
                            if (callbacks.isEmpty()) pendingQuestions.remove(session);
                        }
                    }
                }
                private boolean valid() {
                    return pendingForeground.get(event) == this && generation == pairingGeneration &&
                            acceptsNoticeOwner(owner) && noticeSourceAllowed(owner, session, null);
                }
                private void finish() {
                    remove();
                    postNotice(id,title,preview == null ? body : preview,question,null,owner,null);
                }
                @Override public void run() {
                    synchronized (noticeLock) {
                        if (!valid()) { remove(); return; }
                        SharedPreferences prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
                        if (prefs.contains("seen." + event) || !notificationsAllowed() ||
                                !prefs.getBoolean("enabled", true) ||
                                !prefs.getBoolean(question ? "questions" : "completions", true)) {
                            remove(); return;
                        }
                        // Consume a delivered feed counterpart through the normal deduper,
                        // without making an unnecessary preview request.
                        String transition = session == null ? null :
                                (question ? "question." : "completed.") + session;
                        java.util.ArrayDeque<Long> queue = unmatchedAlerts.get(transition);
                        long now = android.os.SystemClock.elapsedRealtime();
                        if (queue != null && !queue.isEmpty() && queue.peekFirst() > 0 &&
                                now - queue.peekFirst() <= 60000L) { finish(); return; }
                        if (now >= deadline) { finish(); return; }
                        if (started) return;
                        started = true;
                        if (session == null) { if (!feed) finish(); return; }
                        new Thread(() -> {
                            String enriched = null;
                            try {
                                String secret = nativeSavedPeer();
                                boolean current;
                                synchronized (noticeLock) { current = valid(); }
                                if (current && owner.equals(peerOwner(secret)))
                                    enriched = noticePreview(secret, session, question, updatedEpoch);
                            } catch (Exception | LinkageError unavailable) { /* Keep the local fallback. */ }
                            final String fetched = enriched;
                            main.post(() -> {
                                synchronized (noticeLock) {
                                    if (!valid()) { remove(); return; }
                                    // Stopped, failed, or only shortened its context: no completion.
                                    if (!question && fetched != null && fetched.isEmpty()) { remove(); return; }
                                    if (fetched != null && !fetched.trim().isEmpty()) preview = fetched;
                                    if (!feed || android.os.SystemClock.elapsedRealtime() >= deadline) finish();
                                }
                            });
                        }, "ClaudexNoticePreview").start();
                    }
                }
            };
            pendingForeground.put(event, fallback);
            if (question && session != null)
                pendingQuestions.computeIfAbsent(session, ignored -> new java.util.ArrayList<>()).add(fallback);
            // Enrich only when the feed grace is nearly exhausted. A hung native
            // read cannot delay the existing 33s / no-feed 2s posting deadlines.
            main.postDelayed(fallback, feed ? 31000L : 0L);
            main.postDelayed(fallback, feed ? 33000L : 2000L);
        }
    }
    public void notifyFeed(String id,String thread,String title,String body,boolean question,String owner,String sourceKind){
        if(feedRequested())postNotice(id,title,body,question,thread,owner,sourceKind);
    }

    /** appOwner comes only from authenticated feed/fetched payload, never an FCM hint. */
    public void notifyFeed(String id,String thread,String title,String body,boolean question,String owner,String sourceKind,String appOwner,boolean incident){
        if (!acceptsNoticeOwner(owner)) return;
        // A feed event is a partial update. Older hosts and a cold JNI map can
        // omit the owner; only a full authenticated inventory revokes it.
        String brand = ConversationBrand.valid(appOwner);
        if (brand.isEmpty()) brand = ConversationBrand.fromKind(sourceKind);
        if (ConversationBrand.rememberKnown(this, owner, thread, brand))
            NativeBubbleBridge.refreshAvatar(this, thread);
        if(feedRequested())postNotice(id,title,body,question,thread,owner,sourceKind,incident);
    }

    public static String peerOwner(String secret) {
        if (secret == null || secret.isEmpty()) return "";
        try {
            StringBuilder owner = new StringBuilder();
            for (byte b : java.security.MessageDigest.getInstance("SHA-256").digest(secret.getBytes(StandardCharsets.UTF_8)))
                owner.append(String.format(java.util.Locale.US, "%02x", b & 255));
            return owner.toString();
        } catch (java.security.NoSuchAlgorithmException impossible) { throw new IllegalStateException(impossible); }
    }

    public String nativePeerOwner() { return pairingOwner; }

    /** Same authenticated owner index for Android surfaces outside this package. */
    public String conversationAppOwner(String session) { return ConversationBrand.of(this, session); }

    /** Explicit avatar-selection completion from Rust; no notification post. */
    public String refreshNativeAvatar(String id) {
        NativeBubbleBridge.refreshAvatar(this,id);
        return "ok";
    }

    /** Explicit user download only. Rust owns verification and staged cleanup.
     * Returns the MediaStore basename, null on failure, or unsupported on26-28.
     * This method never installs an APK or asks for storage permissions. */
    private static final java.util.Map<String,String> FILE_TYPES=new java.util.HashMap<>();
    static {
        String[] known={"apk","application/vnd.android.package-archive","png","image/png","jpg","image/jpeg","jpeg","image/jpeg",
            "webp","image/webp","gif","image/gif","pdf","application/pdf","csv","text/csv","zip","application/zip","html","text/html",
            "md","text/markdown","mp4","video/mp4","docx","application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "xlsx","application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "pptx","application/vnd.openxmlformats-officedocument.presentationml.presentation"};
        for(int i=0;i<known.length;i+=2)FILE_TYPES.put(known[i],known[i+1]);
    }

    /** Saves to Download/Claudex. A document opens right away; an APK never does. */
    public String saveNativeFile(String arg) {
        if(Build.VERSION.SDK_INT<29)return "unsupported";
        android.net.Uri created=null;
        boolean published=false;
        try {
            if(arg==null||arg.length()>8192)return null;
            org.json.JSONObject request=new org.json.JSONObject(arg);
            String path=request.optString("path"),name=cleanFileName(request.optString("name"));
            if(name==null)return null;
            String kind=fileKind(name),mime=FILE_TYPES.get(kind);
            File files=getFilesDir().getCanonicalFile();
            File root=new File(files,"apk-downloads");
            if(!root.getCanonicalFile().equals(root))return null;
            // Rust names this folder through /data/user/0, which Android links to
            // /data/data inside the app: compare where the file really is.
            File source=new File(path).getCanonicalFile();
            if(!source.equals(new File(root,new File(path).getName()))||!source.isFile())return null;
            String leaf=source.getName();
            if(!leaf.matches("[a-fA-F0-9]{8}-[a-fA-F0-9]{4}-[a-fA-F0-9]{4}-[a-fA-F0-9]{4}-[a-fA-F0-9]{12}\\.[a-z0-9]{2,5}")||!kind.equals(fileKind(leaf)))return null;
            long bytes=source.length(),modified=source.lastModified();
            if(bytes<=0||bytes>512L*1024*1024)return null;
            android.content.ContentValues values=new android.content.ContentValues();
            values.put(android.provider.MediaStore.MediaColumns.DISPLAY_NAME,name);
            values.put(android.provider.MediaStore.MediaColumns.MIME_TYPE,mime);
            values.put(android.provider.MediaStore.MediaColumns.RELATIVE_PATH,android.os.Environment.DIRECTORY_DOWNLOADS+"/Claudex");
            values.put(android.provider.MediaStore.MediaColumns.IS_PENDING,1);
            android.content.ContentResolver resolver=getContentResolver();
            created=resolver.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI,values);
            if(created==null)return null;
            long copied=0;
            try(java.io.FileInputStream input=new java.io.FileInputStream(source);
                java.io.OutputStream output=resolver.openOutputStream(created,"w")) {
                if(output==null)return null;
                byte[] buffer=new byte[65536];int count;
                while((count=input.read(buffer))!=-1){copied+=count;if(copied>bytes)throw new IOException();output.write(buffer,0,count);}
                output.flush();
            }
            if(copied!=bytes||source.length()!=bytes||source.lastModified()!=modified)return null;
            String actual=null;
            try(android.database.Cursor row=resolver.query(created,new String[]{android.provider.MediaStore.MediaColumns.DISPLAY_NAME},null,null,null)) {
                if(row!=null&&row.moveToFirst())actual=row.getString(0);
            }
            if(actual==null||actual.isEmpty())return null;
            android.content.ContentValues ready=new android.content.ContentValues();
            ready.put(android.provider.MediaStore.MediaColumns.IS_PENDING,0);
            if(resolver.update(created,ready,null,null)!=1)return null;
            published=true;
            if(!"apk".equals(kind))try {
                startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(created,mime)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK|Intent.FLAG_GRANT_READ_URI_PERMISSION));
            } catch(RuntimeException noViewer) { /* The saved copy is still there. */ }
            return actual;
        } catch(Exception unavailable) {
            android.util.Log.w("Claudex","File not saved: "+unavailable.getClass().getSimpleName());
            return null;
        }
        finally {
            if(created!=null&&!published)try{getContentResolver().delete(created,null,null);}catch(RuntimeException ignored){ }
        }
    }

    static String fileKind(String name) {
        int dot=name.lastIndexOf('.');
        return dot<1?"":name.substring(dot+1).toLowerCase(java.util.Locale.ROOT);
    }

    static String cleanFileName(String value) {
        if(value==null)return null;
        String name=value.trim();
        if(name.isEmpty()||name.codePointCount(0,name.length())>160||!FILE_TYPES.containsKey(fileKind(name))
                ||name.charAt(0)=='.'||name.matches(".*[\\p{Cntrl}\\\\/:*?\"<>|].*"))return null;
        String kind=fileKind(name),stem=name.substring(0,name.length()-kind.length()-1).trim();
        if(stem.isEmpty()||stem.endsWith("."))return null;
        return stem+"."+kind;
    }

    public boolean acceptsNoticeOwner(String owner) {
        return owner != null && !owner.isEmpty() && owner.equals(pairingOwner);
    }

    // Only match opposite transports, once per transition. Two different
    // completions on the same thread must still produce two notifications.
    private boolean matchOtherTransport(String key, boolean feed, boolean delivered) {
        if (key == null) return false;
        long now = android.os.SystemClock.elapsedRealtime();
        java.util.ArrayDeque<Long> queue = unmatchedAlerts.get(key);
        if (queue == null) {
            if (!delivered) return false;
            if (unmatchedAlerts.size() >= 256)
                unmatchedAlerts.remove(unmatchedAlerts.keySet().iterator().next());
            queue = new java.util.ArrayDeque<>();
            unmatchedAlerts.put(key, queue);
        }
        while (!queue.isEmpty() && now - Math.abs(queue.peekFirst()) > 60000L)
            queue.removeFirst();
        if (!delivered && !queue.isEmpty() && (queue.peekFirst() > 0) != feed) {
            queue.removeFirst();
            if (queue.isEmpty()) unmatchedAlerts.remove(key);
            return true;
        }
        if (delivered) {
            if (queue.size() == 16) queue.removeFirst();
            queue.addLast(feed ? now : -now);
        }
        return false;
    }

    static String canonicalSession(String value) {
        if (value == null || !value.matches("[a-fA-F0-9]{8}-[a-fA-F0-9]{4}-[a-fA-F0-9]{4}-[a-fA-F0-9]{4}-[a-fA-F0-9]{12}")) return null;
        try { return java.util.UUID.fromString(value).toString(); }
        catch (IllegalArgumentException invalid) { return null; }
    }

    /** Long-lived shortcuts outlive app-private caches; retire them on re-pair. */
    private void clearBubbleShortcuts() {
        if (Build.VERSION.SDK_INT < 30) return;
        try {
            ShortcutManager manager = getSystemService(ShortcutManager.class);
            if (manager == null) return;
            java.util.ArrayList<String> ids = new java.util.ArrayList<>();
            java.util.ArrayList<ShortcutInfo> redacted = new java.util.ArrayList<>();
            for (ShortcutInfo shortcut : manager.getShortcuts(ShortcutManager.FLAG_MATCH_DYNAMIC
                    | ShortcutManager.FLAG_MATCH_PINNED | ShortcutManager.FLAG_MATCH_CACHED)) {
                String id = shortcut.getId();
                if (!id.startsWith("cockdex-chat-") || canonicalSession(id.substring(13)) == null) continue;
                ids.add(id);
                // A user-pinned shortcut cannot be removed by the app. Remove
                // its old title/owner/target before disabling that pinned copy.
                redacted.add(new ShortcutInfo.Builder(this, id).setShortLabel("Claudex")
                        .setLongLabel("Claudex").setLongLived(false)
                        .setPerson(new android.app.Person.Builder().setName("Claudex").build())
                        .setIntent(new Intent(this, android.app.NativeActivity.class).setAction(Intent.ACTION_MAIN))
                        .build());
            }
            if (ids.isEmpty()) return;
            manager.updateShortcuts(redacted);
            manager.disableShortcuts(ids, "Ghép nối đã thay đổi. Mở Claudex để chọn phiên.");
            manager.removeLongLivedShortcuts(ids);
        } catch (RuntimeException unavailable) {
            // Old activities still fail the owner check if the OS is locked.
            android.util.Log.w("ClaudexFeed", "Unable to retire old conversation shortcuts");
        }
    }

    /** The foreground Rust router persists opaque notice-token -> session mappings. */
    private String noticeSession(String noticeToken, String feedThread) {
        String session = canonicalSession(feedThread);
        if (session != null) return session;
        File map = new File(getFilesDir(), "cockdex-native-notice-tokens.json");
        if (!map.isFile() || map.length() > 262144) return null;
        try (java.io.FileInputStream input = new java.io.FileInputStream(map)) {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            byte[] buffer = new byte[4096];
            int count;
            while ((count = input.read(buffer)) != -1) {
                if (bytes.size() + count > 262144) return null;
                bytes.write(buffer, 0, count);
            }
            return canonicalSession(new org.json.JSONObject(new String(bytes.toByteArray(), StandardCharsets.UTF_8)).optString(noticeToken, ""));
        } catch (IOException | org.json.JSONException unavailable) { return null; }
    }

    /** Keep the existing embedded component/shortcut identity while the full
     * conversation uses a separate native Android View surface. It does not
     * initialize another process-wide Slint backend or activate the main task. */
    private static boolean inBubble() {
        return Build.VERSION.SDK_INT >= 28 && getProcessName().contains(":bubble");
    }

    /** The app's own chat, opened on one conversation. Each of the bubbles a
     * phone shows at once has a process of its own: one process draws one
     * window, and Android drops a bubble whose process starts anew three times
     * in a minute, as it did when going back and forth between two of them. */
    public static class NativeBubbleActivity extends android.app.NativeActivity {
        private static NativeBubbleActivity drawn;
        private final android.os.Binder life = new android.os.Binder();
        private String session;
        private boolean front;

        @Override protected void onCreate(android.os.Bundle saved) {
            // With more bubbles than processes one starts afresh, and Android
            // brings back whichever is on screen (stateNotNeeded).
            if (drawn != null) android.os.Process.killProcess(android.os.Process.myPid());
            drawn = this;
            session = canonicalSession(getIntent().getStringExtra("bubbleSession"));
            boolean list = session == null && getIntent().hasExtra("bubbleList");
            super.onCreate(null);
            if (session == null && !list || !((ClaudexApplication) getApplication()).acceptsNoticeOwner(getIntent().getStringExtra("noticeOwner"))) finish();
        }
        @Override protected void onResume() { super.onResume(); front = true; tell("shown");
            try { System.loadLibrary("claudex_native_ui"); NativeBubbleBridge.shown(); }
            catch (LinkageError unavailable) { /* It opens as it was left. */ }
        }
        @Override protected void onPause() { tell("hidden"); front = false; super.onPause(); }
        private void tell(String what) { if (front && session != null) BubbleGate.tell(this, what, session, life); }
        @Override protected void onDestroy() {
            super.onDestroy();
            new android.os.Handler(android.os.Looper.getMainLooper()).postDelayed(
                    () -> android.os.Process.killProcess(android.os.Process.myPid()), 300);
        }
    }

    public static final class NativeBubble2 extends NativeBubbleActivity { }
    public static final class NativeBubble3 extends NativeBubbleActivity { }
    public static final class NativeBubble4 extends NativeBubbleActivity { }
    public static final class NativeBubble5 extends NativeBubbleActivity { }
    public static final class NativeListBubble extends NativeBubbleActivity { }
    private static final Class<?>[] BUBBLES = {NativeBubbleActivity.class, NativeBubble2.class, NativeBubble3.class,
            NativeBubble4.class, NativeBubble5.class};

    /** Which of them a chat has: the one it had, or one free, or that of the
     * chat silent for longest. Caller holds noticeLock. */
    private Class<?> bubbleFor(String session) {
        SharedPreferences prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
        String[] held = java.util.Arrays.copyOf(prefs.getString("bubble_places", "").split(",", -1), BUBBLES.length);
        int place = java.util.Arrays.asList(held).indexOf(session);
        if (place < 0) {
            // By the notices written down: one may wait to be posted.
            SharedPreferences notices = getSharedPreferences(BUBBLE_PREFS, MODE_PRIVATE);
            long least = Long.MAX_VALUE;
            // Nor that of a chat whose bubble is there, while another is free.
            java.util.HashSet<String> there = new java.util.HashSet<>();
            for (android.service.notification.StatusBarNotification n : getSystemService(NotificationManager.class).getActiveNotifications())
                if (isBubble(n)) there.add(n.getNotification().getShortcutId());
            for (int i = 0; i < held.length; i++) {
                long at = 0;
                try { at = new org.json.JSONObject(notices.getString(held[i], "")).optLong("posted", 0); }
                catch (org.json.JSONException none) { /* A free place. */ }
                if (there.contains(CHAT + held[i])) at += Long.MAX_VALUE / 2;
                if (at < least) { least = at; place = i; }
            }
            held[place] = session;
            StringBuilder all = new StringBuilder();
            for (int i = 0; i < held.length; i++) all.append(i == 0 ? "" : ",").append(held[i] == null ? "" : held[i]);
            prefs.edit().putString("bubble_places", all.toString()).apply();
        }
        return BUBBLES[place];
    }

    private volatile java.lang.ref.WeakReference<Activity> front = new java.lang.ref.WeakReference<>(null);
    /** The update of the app, for its settings; called from native code. */
    public String appUpdate(String act) {
        return com.riseon.cockdex.rust.AppUpdate.screen(this, front.get(), act);
    }

    /** One request of a bubble; called from native code in its process. */
    public String bubblePeer(String body) { return BubbleGate.ask(this, body); }

    private static final String LIST_TAG = "cockdex-chats", CHAT = "cockdex-chat-";
    /** How many bubbles Android shows at once; the one silent for longest goes. */
    private static final int MOST = 5;

    /** Called from native code: to another bubble, to that of a chat given with
     * its title or else to that of the list. Null once it is on its way; the
     * window left for it stays as it is. */
    public String openBubble(String chat) {
        if (NativeBubbleActivity.drawn == null) return "refused";
        String session = null, title = "";
        try {
            if (!chat.isEmpty()) {
                org.json.JSONObject asked = new org.json.JSONObject(chat);
                session = asked.getString("id");
                title = asked.optString("title");
            }
        } catch (org.json.JSONException invalid) { return "refused"; }
        return BubbleGate.open(this, session, title) ? null : "refused";
    }
    boolean openList() {
        synchronized (noticeLock) {
            return getBubblePreference() == 1 && pairingOwner != null && notificationsAllowed()
                    && postList(getSystemService(NotificationManager.class), pairingOwner, true);
        }
    }

    private static boolean isBubble(android.service.notification.StatusBarNotification n) {
        return (n.getNotification().flags & Notification.FLAG_BUBBLE) != 0;
    }

    /** Open the bubble of a chat, from what its notice says or, without one,
     * with a notice that only the bubble shows. */
    boolean openChat(String id, String title) {
        String session = canonicalSession(id);
        if (session == null || Build.VERSION.SDK_INT < 30) return false;
        synchronized (noticeLock) {
            if (getBubblePreference() != 1 || pairingOwner == null || !notificationsAllowed()) return false;
            try {
                NotificationManager manager = getSystemService(NotificationManager.class);
                String shortcut = CHAT + session;
                for (android.service.notification.StatusBarNotification n : manager.getActiveNotifications()) {
                    Notification.BubbleMetadata had = n.getNotification().getBubbleMetadata();
                    if (had == null || !shortcut.equals(n.getNotification().getShortcutId())) continue;
                    manager.notify(n.getTag(), n.getId(), Notification.Builder.recoverBuilder(this, n.getNotification())
                            .setOnlyAlertOnce(true).setBubbleMetadata(new Notification.BubbleMetadata.Builder(shortcut)
                                    .setDesiredHeight(640).setSuppressNotification(had.isNotificationSuppressed())
                                    .setAutoExpandBubble(true).build()).build());
                    return true;
                }
                ensureChannels();
                String name = cleanTitle(title), said = "Mở từ danh sách chat";
                if (name.isEmpty()) name = "Claudex";
                android.app.Person sender = chatShortcut(session, name, pairingOwner, said);
                PendingIntent tap = PendingIntent.getActivity(this, 0,
                        new Intent(this, com.riseon.cockdex.rust.NativeNotificationClickActivity.class).setAction(Intent.ACTION_VIEW)
                                .putExtra("noticeThread", "feed:" + session).putExtra("noticeOwner", pairingOwner)
                                .setData(android.net.Uri.parse("cockdex://notice/chat/" + session))
                                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP),
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
                manager.notify("cockdex-completed-" + session, 1, new Notification.Builder(this, SILENT_CHANNEL)
                        .setSmallIcon(chatNotificationIcon(session)).setContentTitle(name).setContentText(said)
                        .setLargeIcon(sender.getIcon())
                        .setContentIntent(tap).setAutoCancel(true).setOnlyAlertOnce(true).setShortcutId(shortcut)
                        .setCategory(Notification.CATEGORY_MESSAGE)
                        .setStyle(new Notification.MessagingStyle(new android.app.Person.Builder().setName("Bạn").build())
                                .addMessage(said, System.currentTimeMillis(), sender))
                        .setBubbleMetadata(new Notification.BubbleMetadata.Builder(shortcut).setDesiredHeight(640)
                                .setSuppressNotification(true).setAutoExpandBubble(true).build())
                        .build());
                return true;
            } catch (RuntimeException unavailable) {
                android.util.Log.w("ClaudexFeed", "Bubble of a chat unavailable");
                return false;
            }
        }
    }

    /** What the bubble of a chat stands for, written down for the system. */
    private android.app.Person chatShortcut(String session, String title, String owner, String preview) {
        String shortcutId = CHAT + session;
        Icon avatar = NativeBubbleBridge.avatarIcon(this, session, title);
        android.app.Person sender = new android.app.Person.Builder().setName(title).setKey(shortcutId)
                .setIcon(NativeBubbleBridge.notificationAvatarIcon(this, session, title)).build();
        org.json.JSONObject payload = new org.json.JSONObject();
        try {
            payload.put("session", session).put("owner", owner).put("posted", System.currentTimeMillis())
                    .put("title", title).put("preview", preview);
        } catch (org.json.JSONException invalid) { throw new IllegalArgumentException("Invalid bubble context"); }
        SharedPreferences store = getSharedPreferences(BUBBLE_PREFS, MODE_PRIVATE);
        SharedPreferences.Editor change = store.edit();
        for (java.util.Map.Entry<String,?> entry : store.getAll().entrySet()) {
            try {
                long posted = new org.json.JSONObject(String.valueOf(entry.getValue())).optLong("posted", 0);
                if (System.currentTimeMillis() - posted >= 86400000L) change.remove(entry.getKey());
            } catch (org.json.JSONException invalid) { change.remove(entry.getKey()); }
        }
        change.putString(session, payload.toString()).apply();
        Intent bubble = new Intent(this, bubbleFor(session)).setAction(Intent.ACTION_VIEW)
                .setData(android.net.Uri.parse("cockdex://bubble/" + session))
                .putExtra("bubbleSession", session).putExtra("noticeOwner", owner);
        ShortcutManager shortcuts = getSystemService(ShortcutManager.class);
        if (shortcuts != null) shortcuts.pushDynamicShortcut(new ShortcutInfo.Builder(this, shortcutId)
                .setShortLabel(title).setPerson(sender).setLongLived(true).setIcon(avatar).setIntent(bubble).build());
        return sender;
    }

    /** Beside a bubble of a chat there is always that of the list: thrown away
     * alone, it returns. */
    void keepList() {
        main.postDelayed(() -> {
            synchronized (noticeLock) {
                try {
                    NotificationManager manager = getSystemService(NotificationManager.class);
                    if (pairingOwner == null || !notificationsAllowed()) return;
                    for (android.service.notification.StatusBarNotification n : manager.getActiveNotifications())
                        if (isBubble(n) && !LIST_TAG.equals(n.getTag())) { offerList(manager, pairingOwner); return; }
                } catch (RuntimeException unavailable) { android.util.Log.w("ClaudexFeed", "Bubble of the list unavailable"); }
            }
        }, 1500);
    }

    /** The bubble of Claudex itself, beside those of the chats: it opens the
     * list. Only where Android bubbles every chat; elsewhere it would be one
     * more notice that says nothing. Tells whether it was put there just now.
     * Caller holds noticeLock. */
    private boolean offerList(NotificationManager manager, String owner) {
        if (getBubblePreference() != 1 || manager.getCurrentInterruptionFilter() > NotificationManager.INTERRUPTION_FILTER_ALL) return false;
        int others = 0;
        boolean here = false, noted = false;
        for (android.service.notification.StatusBarNotification n : manager.getActiveNotifications()) {
            if (LIST_TAG.equals(n.getTag())) { noted = true; here = isBubble(n); }
            else if (isBubble(n)) others++;
        }
        if (here) {
            // Never said to be newer, it would be the first that has to go.
            if (others >= MOST - 1) postList(manager, owner, false);
            return false;
        }
        // One that had to go, or was thrown away, waits among the old ones, and
        // the system leaves it there when its notice says nothing new.
        if (noted) manager.cancel(LIST_TAG, 1);
        return postList(manager, owner, false);
    }

    private boolean postList(NotificationManager manager, String owner, boolean open) {
        try {
            String name = "Danh sách chat";
            // The list is navigation, not another conversation named Claudex.
            // Match the Sessions tab, leaving the app insignia to SystemUI.
            int listIcon = getResources().getIdentifier("ic_chat_list", "mipmap", getPackageName());
            Icon icon = Icon.createWithResource(this, listIcon != 0 ? listIcon : getApplicationInfo().icon);
            android.app.Person app = new android.app.Person.Builder().setName(name).setKey(LIST_TAG).setIcon(icon).build();
            Intent target = new Intent(this, NativeListBubble.class).setAction(Intent.ACTION_VIEW)
                    .setData(android.net.Uri.parse("cockdex://bubble/list"))
                    .putExtra("bubbleList", "1").putExtra("noticeOwner", owner);
            getSystemService(ShortcutManager.class).pushDynamicShortcut(new ShortcutInfo.Builder(this, LIST_TAG)
                    .setShortLabel(name).setPerson(app).setLongLived(true).setIcon(icon).setIntent(target).build());
            PendingIntent away = PendingIntent.getBroadcast(this, 0,
                    new Intent(this, QuestionActions.class).setAction(LIST_TAG), PendingIntent.FLAG_IMMUTABLE);
            PendingIntent tap = PendingIntent.getActivity(this, 0, new Intent(this, android.app.NativeActivity.class)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE);
            manager.notify(LIST_TAG, 1, new Notification.Builder(this, SILENT_CHANNEL)
                    .setSmallIcon(notificationIcon()).setContentTitle(name).setContentText("Mở mọi chat của Claudex")
                    .setContentIntent(tap).setShortcutId(LIST_TAG).setOnlyAlertOnce(true).setShowWhen(false)
                    .setCategory(Notification.CATEGORY_MESSAGE)
                    .setStyle(new Notification.MessagingStyle(new android.app.Person.Builder().setName("Bạn").build())
                            .addMessage("Mở mọi chat của Claudex", System.currentTimeMillis(), app))
                    .setBubbleMetadata(new Notification.BubbleMetadata.Builder(LIST_TAG)
                            .setDesiredHeight(640).setSuppressNotification(true).setAutoExpandBubble(open).setDeleteIntent(away).build())
                    .build());
            return true;
        } catch (RuntimeException unavailable) {
            android.util.Log.w("ClaudexFeed", "Bubble of the list unavailable");
            return false;
        }
    }

    /** Leave the bubble for the same conversation in the app. */
    public String openInApp(String session) {
        BubbleGate.tell(this, "open", session, null);
        startActivity(new Intent(this, android.app.NativeActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP));
        return null;
    }

    // A conversation on screen in a bubble. Its notice carries the bubble, so
    // taking the notice down would close it under the person's hands.
    private final java.util.Map<String, android.os.IBinder> openBubbles = new java.util.HashMap<>();
    private final java.util.Set<String> resolvedInBubble = new java.util.HashSet<>();
    void bubbleShown(String id, boolean shown, android.os.IBinder life) {
        String session = canonicalSession(id);
        if (session == null || life == null) return;
        synchronized (noticeLock) {
            if (shown) {
                openBubbles.put(session, life);
                keepList();
                try { life.linkToDeath(() -> bubbleShown(session, false, life), 0); }
                catch (android.os.RemoteException gone) { openBubbles.remove(session); }
            } else if (life.equals(openBubbles.get(session))) {
                openBubbles.remove(session);
                if (resolvedInBubble.remove(session)) clearQuestion(session);
            }
        }
    }

    /** Post again under a tag that is still on screen, and only then. */
    void replaceNotice(String tag, Notification.Builder notice) {
        NotificationManager manager = getSystemService(NotificationManager.class);
        synchronized (noticeLock) {
            for (android.service.notification.StatusBarNotification n : manager.getActiveNotifications())
                if (n.getId() == 1 && tag.equals(n.getTag())) manager.notify(tag, 1, notice.setOnlyAlertOnce(true).build());
        }
    }

    /** Swap a notice's choices for a line about the answer. */
    void noteNotice(String tag, String note) {
        for (android.service.notification.StatusBarNotification n : getSystemService(NotificationManager.class).getActiveNotifications())
            if (n.getId() == 1 && tag.equals(n.getTag()))
                replaceNotice(tag, Notification.Builder.recoverBuilder(this, n.getNotification()).setActions().setSubText(note));
    }

    // Caller holds noticeLock. A callback already dispatched to the main
    // thread also verifies its registration before posting.
    private void cancelPendingQuestions(String session) {
        java.util.ArrayList<Runnable> callbacks = pendingQuestions.remove(session);
        if (callbacks != null) for (Runnable callback : callbacks) {
            main.removeCallbacks(callback);
            pendingForeground.values().remove(callback);
        }
    }

    // Only resolve a specific conversation after its final pending request is
    // gone. A notification click opens a conversation but does not answer it.
    public void clearQuestion(String thread) {
        String session = canonicalSession(thread);
        if (session == null) return;
        synchronized (noticeLock) {
            cancelPendingQuestions(session);
            if (openBubbles.containsKey(session)) { resolvedInBubble.add(session); return; }
            SharedPreferences store = getSharedPreferences(BUBBLE_PREFS, MODE_PRIVATE);
            NotificationManager manager = getSystemService(NotificationManager.class);
            if (manager == null) return;
            try {
                for (android.service.notification.StatusBarNotification n : manager.getActiveNotifications()) {
                    if (n.getId() != 1 || n.getTag() == null || !n.getTag().startsWith("cockdex-question-")) continue;
                    if (("cockdex-chat-" + session).equals(n.getNotification().getShortcutId())) {
                        manager.cancel(n.getTag(), n.getId());
                    }
                }
                store.edit().remove(session).apply();
            } catch (RuntimeException unavailable) {
                android.util.Log.w("ClaudexFeed", "Unable to dismiss resolved question");
            }
        }
    }

    // Expire a bubble answered on a different device only after an observed
    // pending -> resolved transition. Never infer resolution from a failed poll.
    public void reconcileQuestions(String snapshot, String owner) {
        try {
            org.json.JSONObject data = new org.json.JSONObject(snapshot);
            org.json.JSONArray ids = data.optJSONArray("pending_ids");
            if (ids == null || data.has("error")) return;
            java.util.HashSet<String> pending = new java.util.HashSet<>();
            for (int i = 0; i < ids.length(); i++) {
                String id = canonicalSession(ids.optString(i));
                if (id == null) return;
                pending.add(id);
            }
            synchronized (noticeLock) {
                if (!acceptsNoticeOwner(owner)) return;
                SharedPreferences store = getSharedPreferences(BUBBLE_PREFS, MODE_PRIVATE);
                for (java.util.Map.Entry<String, ?> entry : store.getAll().entrySet()) {
                    String session = canonicalSession(entry.getKey());
                    if (session == null || !(entry.getValue() instanceof String)) continue;
                    org.json.JSONObject item = new org.json.JSONObject((String)entry.getValue());
                    if (pending.contains(session)) {
                        if (!item.optBoolean("observedPending")) {
                            item.put("observedPending", true);
                            store.edit().putString(session, item.toString()).apply();
                        }
                    } else if (item.optBoolean("observedPending")) clearQuestion(session);
                }
            }
        } catch (org.json.JSONException ignored) { /* Keep the last known state. */ }
    }

    /** ColorOS darkens the bubbles behind the first, and only looks again at
     * which those are when one is added: one that comes to the front with news
     * stays dark. It is added anew instead. */
    private static boolean staysDark(NotificationManager manager, String tag) {
        if (Build.VERSION.SDK_INT < 30
                || !java.util.Arrays.asList("oppo", "oneplus", "realme").contains(Build.MANUFACTURER.toLowerCase(java.util.Locale.ROOT)))
            return false;
        long own = 0, others = 0;
        for (android.service.notification.StatusBarNotification n : manager.getActiveNotifications()) {
            if (n.getNotification().getBubbleMetadata() == null) continue;
            if (tag.equals(n.getTag())) own = n.getPostTime();
            else others = Math.max(others, n.getPostTime());
        }
        return own > 0 && others > own;
    }

    private void postNotice(String id,String title,String body,boolean question,String thread,String owner,String sourceKind) {
        postNotice(id,title,body,question,thread,owner,sourceKind,false);
    }
    private void postNotice(String id,String title,String body,boolean question,String thread,String owner,String sourceKind,boolean incident) {
        if (id == null || id.trim().isEmpty()) return;
        final String keyId = id.trim();
        if (keyId.length() > 512) return;
        final String kind = incident ? "worker_failure" : question ? "question" : "completed";
        final SharedPreferences prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
        final String seenKey = "seen." + kind + "." + keyId;
        synchronized (noticeLock) {
            if (!acceptsNoticeOwner(owner) || prefs.contains(seenKey) || !notificationsAllowed() || !prefs.getBoolean("enabled",true) ||
                (!incident && !prefs.getBoolean(question?"questions":"completions",true))) return;
            String sessionId = noticeSession(keyId, thread);
            if (!incident && (!noticeSourceAllowed(owner, sessionId, sourceKind) || openBubbles.containsKey(sessionId))) {
                // Consume disabled/unknown events without a sound, shortcut,
                // bubble or retry when a source is later enabled. Nor say what
                // is being read in a bubble.
                prefs.edit().putLong(seenKey, System.currentTimeMillis()).apply();
                return;
            }
            String transition = sessionId == null ? null : kind + "." + sessionId;
            final String said = cleanBody(body);
            final String other = lastAlerts.remove(transition + (thread == null));
            if (!incident && (matchOtherTransport(transition, thread != null, false) ||
                    transition != null && !said.isEmpty() && said.equals(other))) {
                prefs.edit().putLong(seenKey,System.currentTimeMillis()).apply();
                return;
            }
            ensureChannels();
            String safeTitle = cleanTitle(title);
            Intent click = new Intent(this, com.riseon.cockdex.rust.NativeNotificationClickActivity.class)
                    .setAction(Intent.ACTION_VIEW)
                    .putExtra("noticeThread", keyId)
                    .putExtra("noticeOwner", owner)
                    .setData(android.net.Uri.parse("cockdex://notice/" + kind + "/" + android.net.Uri.encode(keyId)))
                    .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            PendingIntent tap = PendingIntent.getActivity(
                    this, 0, click,
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
            boolean muted = prefs.getBoolean("muted", false);
            String channel = muted ? SILENT_CHANNEL : (incident ? WORKER_CHANNEL : question ? QUESTION_CHANNEL : COMPLETED_CHANNEL);
            String safeBody = cleanBody(body);
            if (safeBody.isEmpty()) safeBody = incident ? "Phiên làm việc gặp sự cố." : question
                    ? "Mở Claudex để trả lời câu hỏi đang chờ." : "Tác vụ Claudex đã hoàn thành.";
            Notification.Builder builder = new Notification.Builder(this, channel)
                    .setSmallIcon(chatNotificationIcon(sessionId))
                    .setGroup(CHAT_NOTICES)
                    .setGroupAlertBehavior(Notification.GROUP_ALERT_CHILDREN)
                    .setContentTitle(safeTitle.isEmpty() ? "Claudex" : safeTitle)
                    .setContentText(safeBody)
                    .setContentIntent(tap)
                    .setAutoCancel(true)
                    // One notice, and so one bubble, stands for a session's last
                    // answer. The next answer takes its place and is heard too.
                    .setOnlyAlertOnce(question)
                    .setVisibility(Notification.VISIBILITY_PRIVATE)
                    .setCategory(question ? Notification.CATEGORY_MESSAGE : Notification.CATEGORY_STATUS);
            if (!question) builder.setStyle(new Notification.BigTextStyle().bigText(safeBody));
            // getShortcutId/setShortcutId are available on every supported API
            // (26+). Keep exact-session dismissal on Android 8-10 as well;
            // actual shortcut creation and bubble metadata remain Android 11+.
            if (sessionId != null) builder.setShortcutId("cockdex-chat-" + sessionId);
            if (sessionId != null) builder.setLargeIcon(NativeBubbleBridge.notificationAvatarIcon(this, sessionId,
                    safeTitle.isEmpty() ? "Claudex" : safeTitle));
            final String tag = "cockdex-" + kind + "-" + (question || sessionId == null ? keyId : sessionId);
            // Before the bubble's own record is written: this forgets the old one.
            if (!incident && !question && sessionId != null) clearQuestion(sessionId);
            // Omit bubble metadata if an exact session cannot be resolved.
            QuestionActions.Say say = answer -> builder.setContentText(answer)
                    .setStyle(new Notification.BigTextStyle().bigText(answer));
            if (!incident && sessionId != null && Build.VERSION.SDK_INT >= 30) {
              try {
                String session = sessionId;
                String shortcutId = "cockdex-chat-" + session;
                String preview = safeBody;
                android.app.Person sender = chatShortcut(session, safeTitle.isEmpty() ? "Claudex" : safeTitle, owner,
                        preview.isEmpty() ? "Mở phiên để xem câu hỏi và trả lời." : preview);
                // The avatar JNI may have supplied its authenticated owner on
                // this first render, before an inventory refresh reached Java.
                builder.setSmallIcon(chatNotificationIcon(session));
                android.app.Person me = new android.app.Person.Builder().setName("Bạn").build();
                say = text -> builder.setStyle(new Notification.MessagingStyle(me)
                        .addMessage(text, System.currentTimeMillis(), sender));
                say.text(preview);
                builder.setShortcutId(shortcutId)
                        .setBubbleMetadata(new Notification.BubbleMetadata.Builder(shortcutId)
                                .setDesiredHeight(640)
                                .build());
              } catch (RuntimeException unsupported) {
                android.util.Log.w("ClaudexFeed","Bubble unavailable: "+unsupported.getClass().getSimpleName());
              }
            }
            try {
                NotificationManager manager = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
                if (question && sessionId != null) manager.cancel("cockdex-completed-" + sessionId, 1);
                // The bubble drawn last lies on top, and that is to be the chat's.
                boolean listed = sessionId != null && offerList(manager, owner);
                if (!question && sessionId != null && staysDark(manager, tag)) manager.cancel(tag, 1);
                final QuestionActions.Say told = say;
                Runnable show = () -> {
                    if (!acceptsNoticeOwner(owner)) return;
                    manager.notify(tag, 1, builder.build());
                    main.removeCallbacks(refreshChatSummary);
                    main.postDelayed(refreshChatSummary, 240);
                    if (question && sessionId != null)
                        QuestionActions.offer(this, tag, owner, sessionId, builder, told);
                };
                if (!listed) show.run();
                else main.postDelayed(() -> {
                    try { show.run(); }
                    catch (RuntimeException unavailable) { android.util.Log.w("ClaudexFeed", "Notice unavailable"); }
                }, 1200);
                matchOtherTransport(transition, thread != null, true);
                if (lastAlerts.size() >= 256) lastAlerts.remove(lastAlerts.keySet().iterator().next());
                lastAlerts.put(transition + (thread != null), said);
                SharedPreferences.Editor edit=prefs.edit().putLong(seenKey,System.currentTimeMillis());
                if(thread!=null)edit.putString("target."+keyId,thread).putString("targetOwner."+keyId,owner);
                java.util.Map<String,?> all=prefs.getAll();
                if(all.size()>520){
                    long cutoff=System.currentTimeMillis()-7L*86400000;
                    for(java.util.Map.Entry<String,?> e:all.entrySet()){
                        if(e.getKey().startsWith("seen.") && e.getValue() instanceof Long && (Long)e.getValue()<cutoff){
                            String expired = e.getKey().substring(e.getKey().lastIndexOf('.')+1);
                            edit.remove(e.getKey()).remove("target."+expired).remove("targetOwner."+expired);
                        }
                    }
                }
                edit.apply();
            } catch (RuntimeException ignored) {
                // Keep the event unmarked so a later foreground retry can alert.
            }
        }
    }

    /**
     * Read the system's app-level bubble preference without changing it.
     * Android 12+: 0=none, 1=all, 2=selected conversations.
     * Android 11: 1=all; -2=legacy not-all (cannot distinguish none/selected).
     * -1=unsupported by this app (<Android 11); -3=system query unavailable.
     */
    public int getBubblePreference() {
        if (Build.VERSION.SDK_INT < 30) return -1;
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager == null) return -3;
        try {
            if (Build.VERSION.SDK_INT >= 31) return manager.getBubblePreference();
            return manager.areBubblesAllowed() ? 1 : -2;
        } catch (RuntimeException unavailable) { return -3; }
    }

    /** Open only from an explicit user action; Android keeps control of opt-in. */
    public void openBubbleSettings(final Activity activity) {
        Runnable open = () -> {
            if (activity == null || activity.isFinishing() || activity.isDestroyed()) return;
            // Open in the caller's task so Back cannot expose an unrelated Settings screen.
            if (Build.VERSION.SDK_INT >= 29) {
                Intent bubbles = new Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_BUBBLE_SETTINGS)
                        .putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, getPackageName());
                try {
                    activity.startActivity(bubbles);
                    return;
                } catch (android.content.ActivityNotFoundException | SecurityException unavailable) {
                    // Some OEMs omit the bubble page. Keep the fallback scoped to Claudex.
                }
            }
            Intent notifications = new Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                    .putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, getPackageName());
            try { activity.startActivity(notifications); }
            catch (android.content.ActivityNotFoundException | SecurityException unavailable) {
                android.util.Log.w("ClaudexFeed", "Notification settings unavailable");
            }
        };
        if (Looper.myLooper() == Looper.getMainLooper()) open.run(); else main.post(open);
    }

    /** Request POST_NOTIFICATIONS only once and only from an explicit foreground Activity. */
    public void requestNotifications(final Activity activity) {
        if (activity == null || Build.VERSION.SDK_INT < 33 || activity.isFinishing() || activity.isDestroyed()) return;
        if (checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return;
        final SharedPreferences prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
        synchronized (noticeLock) {
            if (prefs.getBoolean("permission_prompted", false)) return;
            prefs.edit().putBoolean("permission_prompted", true).apply();
        }
        Runnable prompt = () -> {
            if (!activity.isFinishing() && !activity.isDestroyed()) {
                activity.requestPermissions(new String[]{android.Manifest.permission.POST_NOTIFICATIONS}, REQUEST_NOTIFICATIONS);
            }
        };
        if (Looper.myLooper() == Looper.getMainLooper()) prompt.run(); else main.post(prompt);
    }

    /** Store a click target once before forwarding to NativeActivity. */
    public boolean setPendingNoticeThread(String thread, String owner) {
        if (thread == null || thread.trim().isEmpty() || thread.length() > 512) return false;
        synchronized (noticeLock) {
            if (!acceptsNoticeOwner(owner)) return false;
            pendingNoticeThread = thread.trim();
            // Only our non-exported trampoline / bubble writes this mailbox.
            // Never accept a raw feed:UUID from the exported launcher intent.
            getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                    .putString("pending_click", pendingNoticeThread)
                    .putString("pending_click_owner", owner)
                    .putLong("pending_click_at", System.currentTimeMillis()).apply();
            return true;
        }
    }

    /** Return and clear the last notification click target (one-shot). */
    public String consumeNoticeThread() {
        synchronized (noticeLock) {
            String thread = pendingNoticeThread;
            pendingNoticeThread = "";
            SharedPreferences prefs=getSharedPreferences(PREFS,MODE_PRIVATE);
            if (prefs.contains("pending_click")) {
                if (!acceptsNoticeOwner(prefs.getString("pending_click_owner", ""))) thread = "";
                long age = System.currentTimeMillis() - prefs.getLong("pending_click_at", 0L);
                if (thread.isEmpty() && acceptsNoticeOwner(prefs.getString("pending_click_owner", "")) && age >= 0L && age < 60000L)
                    thread = prefs.getString("pending_click", "");
                prefs.edit().remove("pending_click").remove("pending_click_at").remove("pending_click_owner").apply();
            }
            if(!thread.isEmpty() && prefs.contains("target."+thread)){
                if (!acceptsNoticeOwner(prefs.getString("targetOwner."+thread,""))) return "";
                String id=prefs.getString("target."+thread,"");
                prefs.edit().remove("target."+thread).remove("targetOwner."+thread).apply();
                return "feed:"+id;
            }
            return thread;
        }
    }

    /** One-shot handoff from the explicit QR scanner to native Slint. */
    public void setPendingPairingCode(String code) {
        if (code == null || !(code.matches("[A-Za-z0-9_-]{43}") || code.matches("[A-Za-z0-9_-]{64}"))) return;
        synchronized (noticeLock) { pendingPairingCode = code; }
    }

    public String consumePendingPairingCode() {
        synchronized (noticeLock) {
            String code = pendingPairingCode;
            pendingPairingCode = "";
            return code;
        }
    }

    private boolean notificationsAllowed() {
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return false;
        NotificationManager manager = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        return manager == null || manager.areNotificationsEnabled();
    }

    // System auto-grouping (ranker_group) borrows the first child's small
    // icon, which makes a mixed Claude/Codex group look like one provider.
    private static final String CHAT_NOTICES = "claudex.conversations";
    private static final String CHAT_SUMMARY = "claudex.chat-summary";

    private final Runnable refreshChatSummary = () -> {
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager != null) updateChatSummary(manager);
    };

    private void updateChatSummary(NotificationManager manager) {
        try {
            // Do not re-post a dismissed child, or group the list bubble and
            // the bubble-only shortcuts. Android removes an empty group.
            int count = 0;
            for (android.service.notification.StatusBarNotification active : manager.getActiveNotifications()) {
                Notification notice = active.getNotification();
                if (CHAT_NOTICES.equals(notice.getGroup())
                        && (notice.flags & Notification.FLAG_GROUP_SUMMARY) == 0) count++;
            }
            // Cancelling a summary can cancel all remaining children. Leave a
            // one-child group to Android until its last child is dismissed.
            if (count >= 2) {
                Notification summary = new Notification.Builder(this, SILENT_CHANNEL)
                        .setSmallIcon(notificationIcon())
                        .setColor(0xff807b76)
                        .setContentTitle("Claudex")
                        .setContentText("Thông báo từ các cuộc trò chuyện")
                        .setVisibility(Notification.VISIBILITY_PRIVATE)
                        .setGroup(CHAT_NOTICES)
                        .setGroupSummary(true)
                        .setOnlyAlertOnce(true)
                        .setGroupAlertBehavior(Notification.GROUP_ALERT_CHILDREN)
                        .build();
                manager.notify(CHAT_SUMMARY, 2, summary);
            }
        } catch (RuntimeException unsupported) {
            android.util.Log.w("ClaudexFeed", "Unable to refresh conversation group");
        }
    }

    int notificationIcon() {
        int icon = getResources().getIdentifier("ic_claudex_notice", "drawable", getPackageName());
        return icon == 0 ? android.R.drawable.ic_dialog_info : icon;
    }

    int chatNotificationIcon(String session) {
        return ConversationBrand.smallIcon(this, session, notificationIcon());
    }

    private void ensureChannels() {
        if (Build.VERSION.SDK_INT < 26) return;
        NotificationManager manager = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (manager == null) return;
        AudioAttributes audio = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_NOTIFICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                .build();
        if (manager.getNotificationChannel(QUESTION_CHANNEL) == null) {
            NotificationChannel channel = new NotificationChannel(QUESTION_CHANNEL, "Câu hỏi cần trả lời", NotificationManager.IMPORTANCE_HIGH);
            if (Build.VERSION.SDK_INT >= 29) channel.setAllowBubbles(true);
            channel.setSound(android.net.Uri.parse("content://" + SOUND_AUTHORITY + "/question.wav"), audio);
            manager.createNotificationChannel(channel);
        }
        if (manager.getNotificationChannel(WORKER_CHANNEL) == null) {
            manager.createNotificationChannel(new NotificationChannel(WORKER_CHANNEL,
                    "Sự cố phiên làm việc", NotificationManager.IMPORTANCE_DEFAULT));
        }
        if (manager.getNotificationChannel(COMPLETED_CHANNEL) == null) {
            NotificationChannel channel = new NotificationChannel(COMPLETED_CHANNEL, "Hoàn thành tác vụ", NotificationManager.IMPORTANCE_DEFAULT);
            channel.setSound(android.net.Uri.parse("content://" + SOUND_AUTHORITY + "/completed.wav"), audio);
            manager.createNotificationChannel(channel);
        }
        if (manager.getNotificationChannel(SILENT_CHANNEL) == null) {
            NotificationChannel channel = new NotificationChannel(SILENT_CHANNEL, "Thông báo im lặng", NotificationManager.IMPORTANCE_LOW);
            channel.setSound(null, null);
            channel.enableVibration(false);
            manager.createNotificationChannel(channel);
        }
    }

    private static String cleanTitle(String title) {
        if (title == null) return "";
        String value = title.replaceAll("[\\p{Cntrl}]", "").trim();
        return limitCodePoints(value, 120);
    }

    private static String cleanBody(String body) {
        if (body == null) return "";
        return limitCodePoints(body.replaceAll("[\\p{Cntrl}]", "").trim(), 200);
    }

    private static String limitCodePoints(String value, int maximum) {
        int count = value.codePointCount(0, value.length());
        return count > maximum ? value.substring(0, value.offsetByCodePoints(0, maximum)) : value;
    }
}
