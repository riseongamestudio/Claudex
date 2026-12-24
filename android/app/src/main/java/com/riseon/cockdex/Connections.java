package com.riseon.cockdex;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.Handler;
import android.os.Looper;
import android.webkit.CookieManager;
import org.json.JSONArray;
import org.json.JSONObject;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URI;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.List;
import java.util.LinkedHashSet;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/** One paired PC, with aliases learned only after authenticating to that PC. */
final class Connections {
    interface Listener {
        void switchTo(String address);
        void discover();
        void paired();
    }
    private static final String COOKIE = "monitor_control";
    private final SharedPreferences preferences;
    private final ConnectivityManager connectivity;
    private final Listener listener;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final ScheduledExecutorService deadlines = Executors.newSingleThreadScheduledExecutor();
    private final ConnectivityManager.NetworkCallback networkCallback = new ConnectivityManager.NetworkCallback() {
        @Override public void onCapabilitiesChanged(Network network, NetworkCapabilities capabilities) {
            String signature=network.getNetworkHandle()+":"+capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)+":"+capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN);
            main.post(() -> { if(!signature.equals(networkSignature)) { networkSignature=signature; main.removeCallbacks(networkChanged); main.postDelayed(networkChanged,600); } });
        }
        @Override public void onLost(Network network) { main.removeCallbacks(networkChanged); main.postDelayed(networkChanged, 600); }
    };
    private final Runnable networkChanged = this::changedNetwork;
    private int recoveryFailures;
    private final Runnable retryRecovery = () -> recover(false);
    private volatile boolean foreground;
    private boolean busy, allowNewServer, currentReachable;
    private long lastHealthCheck;
    private final ConnectionRoutes.Candidates discoveredCandidates = new ConnectionRoutes.Candidates();
    private Boolean queuedRecovery;
    private volatile int generation;
    private String current = "", observedCookie = "";
    private String networkSignature = "";
    private final Runnable watchCookie = new Runnable() {
        @Override public void run() {
            if (!foreground) return;
            String cookie = authCookie(current);
            if (!cookie.equals(observedCookie)
                    // A desktop restart does not emit an Android network
                    // callback.  Probe often enough to notice that the saved
                    // paired server came back, without waiting for a manual
                    // navigation or a second pairing step.
                    || System.nanoTime()-lastHealthCheck >= TimeUnit.SECONDS.toNanos(3)) refresh();
            main.postDelayed(this, 1500);
        }
    };

    Connections(Context context, SharedPreferences preferences, Listener listener) {
        this.preferences = preferences; this.listener = listener;
        connectivity = (ConnectivityManager) context.getSystemService(Context.CONNECTIVITY_SERVICE);
    }

    private void changedNetwork() {
        if (!foreground) return;
        currentReachable=false; resetRecovery(); listener.discover(); recover(true);
    }

    void selected(String address, boolean userSelected) {
        resetRecovery();
        queuedRecovery = null;
        discoveredCandidates.clear(); currentReachable=false;
        current = ServerAddress.remembered(ServerAddress.parse(address));
        observedCookie = ""; allowNewServer = userSelected; ++generation;
    }

    void start() {
        if (foreground) return;
        foreground = true;
        observedCookie="";
        try { connectivity.registerDefaultNetworkCallback(networkCallback); } catch (RuntimeException ignored) { }
        // Reconsider saved aliases on return to the app even if the network handle
        // stayed the same while the PC's LAN listener came back online.
        listener.discover();
        recover(true);
        main.post(watchCookie);
    }

    void stop() {
        foreground = false; ++generation;
        queuedRecovery=null;
        discoveredCandidates.clear(); currentReachable=false;
        main.removeCallbacks(watchCookie); main.removeCallbacks(networkChanged); main.removeCallbacks(retryRecovery);
        try { connectivity.unregisterNetworkCallback(networkCallback); } catch (RuntimeException ignored) { }
    }

    void destroy() { stop(); worker.shutdownNow(); deadlines.shutdownNow(); }

    boolean hasPairedCookie() {
        try { return !pairedCookie(preferences.getString("server_url", "")).isEmpty(); }
        catch (IllegalArgumentException ignored) { return false; }
    }

    void registerPush(String token, Consumer<Boolean> complete) {
        String address = preferences.getString("server_url", "");
        String server = preferences.getString("paired_server_id", "");
        String secret = preferences.getString("proof_secret", "");
        if (address.isEmpty() || server.isEmpty() || secret.isEmpty()) { complete.accept(null); return; }
        worker.execute(() -> {
            Boolean enabled = null;
            try {
                String cookie = authCookie(address);
                long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(12);
                if (!cookie.isEmpty() && prove(address, server, secret, deadline)) {
                    JSONObject status = get(address, "/api/control/status", cookie, deadline);
                    if (status != null && status.optBoolean("authenticated")) {
                        if (!status.optBoolean("push_available") && token != null) enabled = false;
                        else {
                            JSONObject result = exchange(address, "/api/control/push", cookie, deadline,
                                    new JSONObject().put("token", token == null ? JSONObject.NULL : token), status.optString("csrf"));
                            if (result != null) enabled = result.optBoolean("enabled");
                        }
                    }
                }
            } catch (Exception ignored) { }
            Boolean result = enabled;
            main.post(() -> complete.accept(server.equals(preferences.getString("paired_server_id", "")) ? result : null));
        });
    }

    static final class NotificationResult {
        final String state, message;
        NotificationResult(String state, String message) { this.state = state; this.message = message; }
    }

    /** One explicit notification action; never retry a POST on another address. */
    void respondNotification(String server, String thread, String key, String choice, String operation,
                             String answer, Consumer<String> progress, Consumer<NotificationResult> complete) {
        String address = preferences.getString("server_url", "");
        String secret = preferences.getString("proof_secret", "");
        String cookie;
        try { cookie = pairedCookie(address); }
        catch (IllegalArgumentException invalid) { cookie = ""; }
        if (address.isEmpty() || secret.isEmpty() || cookie.isEmpty()
                || !server.equals(preferences.getString("paired_server_id", ""))) {
            complete.accept(new NotificationResult("rejected", "Chưa kết nối máy tính. Chạm để mở Cockdex."));
            return;
        }
        String pairedCookie = cookie;
        worker.execute(() -> {
            NotificationResult result;
            try {
                long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(24);
                String target = null;
                JSONObject status = null;
                for (String alias : ConnectionRoutes.ordered(address, savedAliases(), wifi(), true)) {
                    long attempt = Math.min(deadline, System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(ConnectionRoutes.probeMillis(alias)));
                    if (!prove(alias, server, secret, attempt)) continue;
                    JSONObject candidate = get(alias, "/api/control/status", pairedCookie, attempt);
                    if (candidate != null && candidate.optBoolean("authenticated") && !candidate.optString("csrf").isEmpty()) {
                        target = alias; status = candidate; break;
                    }
                }
                if (target == null || !server.equals(preferences.getString("paired_server_id", ""))) {
                    result = new NotificationResult("rejected", "Không kết nối được máy tính đã ghép. Chạm để mở Cockdex.");
                } else {
                    JSONObject pending = notificationStatus(target, pairedCookie, thread, key, deadline);
                    if (pending == null) result = new NotificationResult("rejected", "Chưa kiểm tra được yêu cầu. Chạm để mở Cockdex.");
                    else if (!pending.optBoolean("pending", true)) result = new NotificationResult("resolved", "");
                    else if (!"pending".equals(pending.optString("state", "pending")))
                        result = new NotificationResult("waiting", "Đang chờ Codex xác nhận. Chạm để mở Cockdex.");
                    else {
                        JSONObject body = new JSONObject().put("thread_id", thread).put("request_key", key)
                                .put("choice", choice).put("operation_id", operation);
                        if (answer != null) body.put("answer", answer);
                        ExchangeResult posted = exchangeResult(target, "/api/control/notification/respond", pairedCookie,
                                Math.min(deadline, System.nanoTime() + TimeUnit.SECONDS.toNanos(12)), body, status.optString("csrf"));
                        if (posted.status == 200 && posted.body != null && posted.body.optBoolean("accepted")) {
                            main.post(() -> progress.accept("Đang chờ Codex xác nhận…"));
                            result = confirmNotification(target, pairedCookie, thread, key, deadline);
                        } else {
                            JSONObject after = notificationStatus(target, pairedCookie, thread, key, deadline);
                            if (after != null && !after.optBoolean("pending", true)) result = new NotificationResult("resolved", "");
                            else if (after != null && "uncertain".equals(after.optString("state")))
                                result = new NotificationResult("uncertain", "Codex chưa xác nhận kết quả. Chạm để kiểm tra trong Cockdex.");
                            else if (after != null && !"pending".equals(after.optString("state", "pending")))
                                result = new NotificationResult("waiting", "Đang chờ Codex xác nhận. Chạm để mở Cockdex.");
                            else if (posted.status >= 400 && posted.status < 500) {
                                String error = posted.body == null ? "Không gửi được lựa chọn." : NotificationPreview.clean(posted.body.optString("error"), 220, false);
                                result = new NotificationResult("rejected", error + " Chạm để mở Cockdex.");
                            } else result = new NotificationResult("uncertain", "Chưa xác định kết quả gửi. Chạm để kiểm tra trong Cockdex.");
                        }
                    }
                }
            } catch (Exception failure) {
                result = new NotificationResult("uncertain", "Chưa xác định kết quả gửi. Chạm để kiểm tra trong Cockdex.");
            }
            NotificationResult outcome = result;
            main.post(() -> complete.accept(server.equals(preferences.getString("paired_server_id", ""))
                    ? outcome : new NotificationResult("resolved", "")));
        });
    }

    private JSONObject notificationStatus(String address, String cookie, String thread, String key, long deadline) {
        return get(address, "/api/control/notification/status?thread_id=" + thread + "&request_key=" + key,
                cookie, Math.min(deadline, System.nanoTime() + TimeUnit.SECONDS.toNanos(2)));
    }

    private NotificationResult confirmNotification(String address, String cookie, String thread, String key, long deadline) {
        long until = Math.min(deadline, System.nanoTime() + TimeUnit.SECONDS.toNanos(5));
        while (System.nanoTime() < until && !Thread.currentThread().isInterrupted()) {
            JSONObject state = notificationStatus(address, cookie, thread, key, until);
            if (state != null && !state.optBoolean("pending", true)) return new NotificationResult("resolved", "");
            if (state != null && "uncertain".equals(state.optString("state")))
                return new NotificationResult("uncertain", "Codex chưa xác nhận kết quả. Chạm để kiểm tra trong Cockdex.");
            try { Thread.sleep(400); } catch (InterruptedException stopped) { Thread.currentThread().interrupt(); break; }
        }
        return new NotificationResult("waiting", "Đang chờ Codex xác nhận. Chạm để mở Cockdex.");
    }

    void refresh() {
        if (!foreground || busy || current.isEmpty()) return;
        String cookie = authCookie(current);
        observedCookie = cookie;
        lastHealthCheck = System.nanoTime();
        if (cookie.isEmpty()) {
            if (!allowNewServer && !preferences.getString("paired_server_id", "").isEmpty()) recover(false);
            return;
        }
        int run = generation; String address = current; boolean permitNew = allowNewServer;
        busy = true;
        worker.execute(() -> {
            JSONObject info = get(address, "/api/control/connection-info", cookie);
            main.post(() -> {
                if (!foreground || run != generation) { operationFinished(); return; }
                currentReachable=info!=null && remember(address, info, permitNew);
                operationFinished();
                if (currentReachable) listener.paired();
                else if (!permitNew) {
                    // A desktop restart may not emit an Android network callback.
                    // Recover saved aliases after the failed probe. The previous
                    // busy guard ran before operationFinished() cleared busy, so
                    // recovery was silently skipped.
                    listener.discover();
                    recover(false);
                }
            });
        });
    }

    private boolean remember(String address, JSONObject info, boolean permitNew) {
        String id = info.optString("server_id"), secret = info.optString("proof_secret");
        String expected = preferences.getString("paired_server_id", "");
        if (!id.matches("[0-9a-fA-F-]{36}") || !secret.matches("[0-9a-fA-F]{64}")
                || (!expected.isEmpty() && !expected.equals(id) && !permitNew)) return false;
        JSONArray source = info.optJSONArray("origins");
        List<String> advertised = new ArrayList<>();
        if (source != null) for(int index=0; index<source.length() && index<32; index++) advertised.add(source.optString(index));
        List<String> aliases = ConnectionRoutes.merge(address, advertised, savedAliases(), id.equals(expected));
        preferences.edit().putString("paired_server_id", id).putString("proof_secret", secret)
                .putString("paired_server_name", info.optString("name", "PC đã ghép"))
                .putString("server_aliases", new JSONArray(aliases).toString()).apply();
        allowNewServer = false;
        return true;
    }

    /** Restore the existing pairing before the first page at a changed origin. */
    void prepareNavigation(String address, Runnable ready) {
        // An existing origin-scoped cookie needs no transfer or network round
        // trip. Alias credentials are only installed after the proof below.
        if (!authCookie(address).isEmpty()) { ready.run(); return; }
        String id = preferences.getString("paired_server_id", ""), secret = preferences.getString("proof_secret", "");
        String cookie = pairedCookie(address);
        if (id.isEmpty() || secret.isEmpty() || cookie.isEmpty()) { ready.run(); return; }
        int run = generation;
        worker.execute(() -> {
            long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(ConnectionRoutes.probeMillis(address));
            boolean samePC = prove(address, id, secret, deadline);
            main.post(() -> {
                if (run != generation) return;
                if (!samePC) { ready.run(); return; }
                String attributes = COOKIE + "=" + cookie + "; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict"
                        + (address.startsWith("https:") ? "; Secure" : "");
                CookieManager.getInstance().setCookie(origin(address)+"/api/control/status", attributes, accepted -> {
                    if (run != generation) return;
                    CookieManager.getInstance().flush();
                    ready.run();
                });
            });
        });
    }

    /** No discovery address reaches this function: candidates are previously authenticated aliases. */
    void recover(boolean preferNetwork) {
        if (!foreground || current.isEmpty()) return;
        if (!preferNetwork) currentReachable=false;
        // A manual selection gets its first navigation attempt. Background
        // network preference must not immediately undo the user's choice.
        // Explicit failure/slow-load recovery (preferNetwork=false) still runs.
        if (allowNewServer && preferNetwork) return;
        if (busy) { queuedRecovery=queuedRecovery==null?preferNetwork:queuedRecovery&&preferNetwork; return; }
        String id = preferences.getString("paired_server_id", "");
        String secret = preferences.getString("proof_secret", "");
        String cookie = pairedCookie(current);
        if (id.isEmpty() || secret.isEmpty() || cookie.isEmpty()) return;
        boolean wifi = wifi();
        List<String> aliases = ConnectionRoutes.ordered(current, savedAliases(), wifi, preferNetwork);
        main.removeCallbacks(retryRecovery);
        int run = generation; String previous = current;
        busy = true;
        worker.execute(() -> {
            String found = null;
            JSONObject foundInfo = null;
            long overall = System.nanoTime()+TimeUnit.SECONDS.toNanos(20);
            for (String address : aliases) {
                if (Thread.currentThread().isInterrupted() || !foreground || run != generation || System.nanoTime() >= overall) break;
                long deadline=Math.min(overall, System.nanoTime()+TimeUnit.MILLISECONDS.toNanos(ConnectionRoutes.probeMillis(address)));
                if (!prove(address, id, secret,deadline)) continue;
                JSONObject info = get(address, "/api/control/connection-info", cookie,deadline);
                if (info != null && id.equals(info.optString("server_id")) && secret.equals(info.optString("proof_secret"))) {
                    found = address; foundInfo = info; break;
                }
            }
            String result = found; JSONObject info = foundInfo;
            main.post(() -> {
                if (!foreground || run != generation) { operationFinished(); return; }
                if (result == null) { currentReachable=false; operationFinished(); if(wifi) listener.discover(); if(!busy) scheduleRecovery(); return; }
                remember(result, info, false);
                currentReachable=true; lastHealthCheck=System.nanoTime();
                resetRecovery();
                if (ConnectionRoutes.keepCurrentPage(preferNetwork, previous, result, authCookie(result), cookie)) {
                    operationFinished();
                    listener.paired();
                    return;
                }
                String attributes = COOKIE + "=" + cookie + "; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict"
                        + (result.startsWith("https:") ? "; Secure" : "");
                CookieManager.getInstance().setCookie(result + "/api/control/status", attributes, accepted -> {
                    if (!Boolean.TRUE.equals(accepted) || !foreground || run != generation) { operationFinished(); if(foreground) scheduleRecovery(); return; }
                    CookieManager.getInstance().flush();
                    current = result + "/";
                    observedCookie = cookie;
                    preferences.edit().putString("server_url", current).apply();
                    listener.switchTo(current);
                    operationFinished();
                    listener.paired();
                });
            });
        });
    }

    void discovered(String address, String advertisedId) {
        String id = preferences.getString("paired_server_id", ""), secret = preferences.getString("proof_secret", "");
        String cookie = pairedCookie(current);
        if (!foreground || allowNewServer || currentReachable || id.isEmpty() || !id.equals(advertisedId) || secret.isEmpty() || cookie.isEmpty()) return;
        if (busy) { discoveredCandidates.add(address,advertisedId,id); return; }
        int run = generation; busy = true;
        worker.execute(() -> {
            long deadline=System.nanoTime()+TimeUnit.MILLISECONDS.toNanos(ConnectionRoutes.probeMillis(address));
            JSONObject info = prove(address,id,secret,deadline) ? get(address,"/api/control/connection-info",cookie,deadline) : null;
            main.post(() -> {
                if (!foreground || run != generation || info == null || !id.equals(info.optString("server_id"))
                        || !secret.equals(info.optString("proof_secret")) || !remember(address,info,false)) { operationFinished(); if(foreground&&!busy&&!currentReachable) scheduleRecovery(); return; }
                String attributes = COOKIE + "=" + cookie + "; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict"
                        + (address.startsWith("https:") ? "; Secure" : "");
                CookieManager.getInstance().setCookie(origin(address)+"/api/control/status",attributes,accepted -> {
                    if (!Boolean.TRUE.equals(accepted) || !foreground || run != generation) { operationFinished(); return; }
                    CookieManager.getInstance().flush(); current=origin(address)+"/"; observedCookie=cookie;
                    currentReachable=true; lastHealthCheck=System.nanoTime();
                    resetRecovery();
                    preferences.edit().putString("server_url",current).apply(); listener.switchTo(current);
                    operationFinished();
                    listener.paired();
                });
            });
        });
    }

    private boolean prove(String address, String id, String secret,long deadline) {
        try {
            byte[] nonceBytes = new byte[32]; new SecureRandom().nextBytes(nonceBytes);
            String nonce = hex(nonceBytes);
            JSONObject proof = get(address, "/api/connection-proof?nonce=" + nonce, "",deadline);
            String candidateOrigin = origin(address);
            if (proof == null || !id.equals(proof.optString("server_id")) || !candidateOrigin.equals(proof.optString("origin"))) return false;
            return ConnectionProof.verify(secret,nonce,id,candidateOrigin,proof.optString("server_id"),proof.optString("origin"),proof.optString("proof"));
        } catch (Exception ignored) { return false; }
    }

    private JSONObject get(String address, String path, String cookie) {
        return get(address,path,cookie,System.nanoTime()+TimeUnit.MILLISECONDS.toNanos(ConnectionRoutes.probeMillis(address)));
    }
    private JSONObject get(String address, String path, String cookie,long deadline) {
        return exchange(address, path, cookie, deadline, null, "");
    }

    private JSONObject exchange(String address, String path, String cookie, long deadline, JSONObject body, String csrf) {
        ExchangeResult result = exchangeResult(address, path, cookie, deadline, body, csrf);
        return result.status == 200 ? result.body : null;
    }

    private static final class ExchangeResult {
        final int status;
        final JSONObject body;
        ExchangeResult(int status, JSONObject body) { this.status = status; this.body = body; }
    }

    private ExchangeResult exchangeResult(String address, String path, String cookie, long deadline, JSONObject body, String csrf) {
        HttpURLConnection connection = null;
        ScheduledFuture<?> watchdog=null;
        try {
            int remaining=(int)TimeUnit.NANOSECONDS.toMillis(deadline-System.nanoTime());
            if(remaining<=0) return new ExchangeResult(-1, null);
            connection = (HttpURLConnection) new java.net.URL(origin(address) + path).openConnection();
            HttpURLConnection active=connection;
            watchdog=deadlines.schedule(active::disconnect,remaining,TimeUnit.MILLISECONDS);
            connection.setConnectTimeout(Math.min(ConnectionRoutes.connectMillis(address),remaining));
            connection.setReadTimeout(body == null ? Math.min(ConnectionRoutes.readMillis(address),remaining) : remaining);
            connection.setInstanceFollowRedirects(false);
            connection.setRequestProperty("Accept", "application/json");
            if (!cookie.isEmpty()) connection.setRequestProperty("Cookie", COOKIE + "=" + cookie);
            if (body != null) {
                connection.setRequestMethod("POST");
                connection.setRequestProperty("Origin", origin(address));
                connection.setRequestProperty("Content-Type", "application/json");
                connection.setRequestProperty("X-Monitor-CSRF", csrf);
                byte[] data = body.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8);
                connection.setDoOutput(true);
                connection.setFixedLengthStreamingMode(data.length);
                try (java.io.OutputStream output = connection.getOutputStream()) { output.write(data); }
            }
            int status = connection.getResponseCode();
            InputStream response = status >= 200 && status < 400 ? connection.getInputStream() : connection.getErrorStream();
            if (response == null) return new ExchangeResult(status, null);
            try (InputStream stream = response; ByteArrayOutputStream bytes = new ByteArrayOutputStream()) {
                byte[] buffer = new byte[2048]; int size;
                while((size = stream.read(buffer)) != -1) {
                    if (bytes.size() + size > 32768 || System.nanoTime()>deadline) return new ExchangeResult(status, null);
                    bytes.write(buffer,0,size);
                }
                return new ExchangeResult(status, new JSONObject(bytes.toString("UTF-8")));
            }
        } catch (Exception ignored) { return new ExchangeResult(-1, null); }
        finally { if(watchdog != null) watchdog.cancel(false); if(connection != null) connection.disconnect(); }
    }

    private List<String> savedAliases() {
        List<String> result = new ArrayList<>();
        try {
            JSONArray saved = new JSONArray(preferences.getString("server_aliases", "[]"));
            for(int index=0;index<saved.length() && index<8;index++) result.add(saved.getString(index));
        } catch (Exception ignored) { }
        return result;
    }
    private String pairedCookie(String address) {
        String cookie = authCookie(address);
        if (!cookie.isEmpty() || preferences.getString("paired_server_id", "").isEmpty()) return cookie;
        for(String alias:savedAliases()) {
            try { cookie=authCookie(alias); if(!cookie.isEmpty()) return cookie; } catch (IllegalArgumentException ignored) { }
        }
        return "";
    }
    private void resetRecovery() { recoveryFailures=0; main.removeCallbacks(retryRecovery); }
    private void scheduleRecovery() {
        if (!foreground) return;
        main.removeCallbacks(retryRecovery);
        main.postDelayed(retryRecovery, ConnectionRoutes.retryMillis(recoveryFailures++));
    }
    private String authCookie(String address) {
        if (address.isEmpty()) return "";
        String cookies = CookieManager.getInstance().getCookie(origin(address) + "/");
        if (cookies == null || !cookies.contains(COOKIE+"=")) cookies = CookieManager.getInstance().getCookie(origin(address) + "/api/control/status");
        if (cookies != null) for(String pair : cookies.split(";")) {
            String value = pair.trim();
            if (value.startsWith(COOKIE + "=")) return value.substring(COOKIE.length()+1);
        }
        return "";
    }
    private boolean wifi() {
        NetworkCapabilities capabilities = connectivity.getNetworkCapabilities(connectivity.getActiveNetwork());
        if(capabilities != null && capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) return true;
        // A VPN may be the default network without advertising its Wi-Fi transport.
        // A connected Wi-Fi network still makes the LAN worth a bounded probe.
        for(Network network:connectivity.getAllNetworks()) {
            capabilities=connectivity.getNetworkCapabilities(network);
            if(capabilities!=null&&capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) return true;
        }
        return false;
    }
    private void operationFinished() {
        busy=false;
        if (currentReachable) discoveredCandidates.clear();
        else if (foreground) {
            String candidate=discoveredCandidates.poll();
            if (candidate!=null) {
                String id=preferences.getString("paired_server_id", "");
                discovered(candidate,id);
                return;
            }
        }
        Boolean pending=queuedRecovery;queuedRecovery=null;
        if(foreground&&pending!=null)main.post(()->recover(pending));
    }
    private static String origin(String address) {
        URI uri = ServerAddress.parse(address);
        return uri.getScheme() + "://" + uri.getRawAuthority();
    }
    private static String hex(byte[] bytes) { StringBuilder result=new StringBuilder(); for(byte value:bytes) result.append(String.format(java.util.Locale.ROOT,"%02x",value&255)); return result.toString(); }
}
