package com.riseon.cockdex;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.webkit.WebView;
import android.webkit.CookieManager;
import java.net.URI;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONObject;

/** Tests actual production routing against the paired PC, without changing its auth store. */
public final class PairingRouteInstrumentation extends Instrumentation {
    private final JSONObject report = new JSONObject();
    private Connections active;
    private WebView ownedWebView;
    private SharedPreferences canonical;
    private Map<String, ?> baseline;
    private Bundle arguments;

    @Override public void onCreate(Bundle arguments) { super.onCreate(arguments); this.arguments=arguments; start(); }

    private void check(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }

    private static boolean same(Object left, Object right) { return left == null ? right == null : left.equals(right); }

    @Override public void onStart() {
        if(arguments!=null && "true".equals(arguments.getString("startup_resume_host_qa"))) {
            new StartupResumeFixture(this,true).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("startup_resume_qa"))) {
            new StartupResumeFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("uiux_perf_qa"))) {
            new UiuxPerfFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("live_pc_nsd_qa"))) {
            new LivePcNsdFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("native_camera_qa"))) {
            new CameraCaptureFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("native_question025_qa"))) {
            new NativeQuestion025Fixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("native_question_qa"))) {
            new NativeQuestionFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("single_tap_qa"))) {
            new SingleTapSendFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("native_attachments_qa"))) {
            new NativeAttachmentsFixture(this,"true".equals(arguments.getString("gallery_focus_only"))).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("native_message_qa"))) {
            new NativeMessageFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("native_paint_probe"))) {
            new NativePaintFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("image_gesture"))) {
            new ImageGestureFixture(this).run();
            return;
        }
        if(arguments!=null && "true".equals(arguments.getString("mdns"))) {
            new MulticastRouteFixture(this).run();
            return;
        }
        try {
            report.put("surface", "owned Android instrumentation using actual Connections and CookieManager");
            report.put("actual_network_proof_and_auth", true);
            report.put("discovered_candidate_injected", true);
            report.put("actual_mdns_packet", false);
            report.put("model_calls", 0);
            canonical = getTargetContext().getSharedPreferences("cockpit", 0);
            baseline = canonical.getAll();
            String current = canonical.getString("server_url", "");
            String id = canonical.getString("paired_server_id", "");
            String proof = canonical.getString("proof_secret", "");
            check(!current.isEmpty() && !id.isEmpty() && !proof.isEmpty(), "Existing pairing required");
            String origin = ConnectionRoutes.origin(current), candidate = "";
            JSONArray aliases = new JSONArray(canonical.getString("server_aliases", "[]"));
            for (int n=0;n<aliases.length();n++) {
                String address=aliases.getString(n);
                if (!ConnectionRoutes.origin(address).equals(origin) && ServerAddress.parse(address).getHost().endsWith(".ts.net")) candidate=address;
            }
            check(!candidate.isEmpty(), "Authenticated tailnet alias required");
            String alternate = candidate;
            // The emulator has no OPPO Tailscale/MagicDNS service. Use a real
            // live LAN origin after a synthetic closed old port, not a DNS mock.
            String live = origin;
            URI address = ServerAddress.parse(current);
            String dead = new URI(address.getScheme(),null,address.getHost(),58997,"/",null,null).toASCIIString();
            Context context=getTargetContext();
            // The production launcher is singleTask. We need its Context and
            // cookie store, not a second launch monitored by startActivitySync.
            runOnMainSync(() -> ownedWebView=new WebView(context));
            String cookies=CookieManager.getInstance().getCookie(origin+"/");
            check(cookies!=null && cookies.contains("monitor_control="), "Existing target-app cookie unavailable");
            report.put("old_origin",ConnectionRoutes.origin(dead));
            report.put("discovered_origin",live);
            report.put("fixture_boundary","same LAN host, closed old port; injected discovery, no physical network switch");
            MemoryPreferences isolated = new MemoryPreferences(baseline);
            isolated.edit().putString("server_url",dead).putString("server_aliases",new JSONArray(Collections.singletonList(ConnectionRoutes.origin(dead))).toString()).apply();
            check(!isolated.getString("server_aliases", "").contains(live), "New candidate must not be a remembered route");
            CountDownLatch switched = new CountDownLatch(1);
            String[] recovered = {""};
            long began = System.nanoTime();
            runOnMainSync(() -> {
                active = new Connections(context,isolated,new Connections.Listener() {
                    public void discover() { }
                    public void paired() { }
                    public void switchTo(String route) { recovered[0]=route; switched.countDown(); }
                });
                active.selected(dead,false);
                active.start();
                // start() has a real bounded probe in flight. Discovery must not
                // drop this new same-ID candidate while that worker is busy.
                active.discovered(live,id);
            });
            check(switched.await(15,TimeUnit.SECONDS), "Busy recovery lost the new same-PC candidate");
            check(ConnectionRoutes.origin(recovered[0]).equals(ConnectionRoutes.origin(live)), "Recovery did not use discovered origin");
            check(isolated.getString("paired_server_id", "").equals(id) && isolated.getString("proof_secret", "").equals(proof), "Recovery changed paired identity");
            report.put("dead_old_origin_new_discovered_recovered",true);
            report.put("recovery_ms",TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-began));
            report.put("new_candidate_was_not_remembered",true);
            runOnMainSync(() -> active.destroy());
            active=null;

            MemoryPreferences healthy = new MemoryPreferences(baseline);
            CountDownLatch paired = new CountDownLatch(1);
            int[] switches = {0};
            runOnMainSync(() -> {
                active = new Connections(context,healthy,new Connections.Listener() {
                    public void discover() { }
                    public void paired() { paired.countDown(); }
                    public void switchTo(String route) { switches[0]++; }
                });
                active.selected(current,false);
                active.start();
                active.discovered(alternate,id);
            });
            check(paired.await(12,TimeUnit.SECONDS), "Healthy current route did not authenticate");
            Thread.sleep(1800);
            check(switches[0]==0 && healthy.getString("server_url", "").equals(current), "Healthy route was replaced by another network profile");
            report.put("healthy_current_route_stable",true);
            report.put("canonical_phone_identity_unchanged",same(baseline.get("paired_server_id"),canonical.getAll().get("paired_server_id")) && same(baseline.get("proof_secret"),canonical.getAll().get("proof_secret")));
            report.put("canonical_phone_url_unchanged",same(baseline.get("server_url"),canonical.getAll().get("server_url")));
            check(report.getBoolean("canonical_phone_identity_unchanged") && report.getBoolean("canonical_phone_url_unchanged"), "Canonical pairing changed");
            report.put("pass",true);
        } catch(Throwable error) {
            try { report.put("pass",false); report.put("error",error.getClass().getSimpleName()+": "+error.getMessage()); } catch(Exception ignored) { }
        } finally {
            if(active!=null) runOnMainSync(() -> active.destroy());
            if(ownedWebView!=null) runOnMainSync(() -> ownedWebView.destroy());
            Bundle result=new Bundle();result.putString("cockdex_route_report",report.toString());
            finish(report.optBoolean("pass")?Activity.RESULT_OK:Activity.RESULT_CANCELED,result);
        }
    }

    /** Keeps test route metadata in memory; no extra auth/profile file is written. */
    static final class MemoryPreferences implements SharedPreferences {
        private final Map<String,Object> values = Collections.synchronizedMap(new HashMap<>());
        MemoryPreferences(Map<String,?> source) { values.putAll(source); }
        public Map<String,?> getAll() { synchronized(values) { return new HashMap<>(values); } }
        public String getString(String k,String d) { Object v=values.get(k);return v instanceof String?(String)v:d; }
        @SuppressWarnings("unchecked") public Set<String> getStringSet(String k,Set<String> d) { Object v=values.get(k);return v instanceof Set?new HashSet<>((Set<String>)v):d; }
        public int getInt(String k,int d) { Object v=values.get(k);return v instanceof Integer?(Integer)v:d; }
        public long getLong(String k,long d) { Object v=values.get(k);return v instanceof Long?(Long)v:d; }
        public float getFloat(String k,float d) { Object v=values.get(k);return v instanceof Float?(Float)v:d; }
        public boolean getBoolean(String k,boolean d) { Object v=values.get(k);return v instanceof Boolean?(Boolean)v:d; }
        public boolean contains(String k) { return values.containsKey(k); }
        public void registerOnSharedPreferenceChangeListener(OnSharedPreferenceChangeListener listener) { }
        public void unregisterOnSharedPreferenceChangeListener(OnSharedPreferenceChangeListener listener) { }
        public Editor edit() { return new Editor() {
            private final Map<String,Object> changes = new HashMap<>();
            private final Set<String> removed = new HashSet<>();
            private boolean clear;
            private Editor put(String k,Object v) { if(v==null)return remove(k);changes.put(k,v);removed.remove(k);return this; }
            public Editor putString(String k,String v) { return put(k,v); }
            public Editor putStringSet(String k,Set<String> v) { return put(k,v==null?null:new HashSet<>(v)); }
            public Editor putInt(String k,int v) { return put(k,v); }
            public Editor putLong(String k,long v) { return put(k,v); }
            public Editor putFloat(String k,float v) { return put(k,v); }
            public Editor putBoolean(String k,boolean v) { return put(k,v); }
            public Editor remove(String k) { removed.add(k);changes.remove(k);return this; }
            public Editor clear() { clear=true;return this; }
            public boolean commit() { synchronized(values) { if(clear)values.clear();for(String k:removed)values.remove(k);values.putAll(changes); }return true; }
            public void apply() { commit(); }
        }; }
    }
}
