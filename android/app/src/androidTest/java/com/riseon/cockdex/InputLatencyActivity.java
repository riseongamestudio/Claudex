package com.riseon.cockdex;

import android.app.Activity;
import android.content.pm.PackageInfo;
import android.graphics.Color;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.util.AtomicFile;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.LinearLayout;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONObject;

/** One owned static trial. Callback clocks do not establish a displayed frame. */
public final class InputLatencyActivity extends Activity {
    private static final String REPORT_FILE = "android-input-latency.json";
    private static final String BRIDGE = "OwnedInputTrial";
    private static final int MAX_EVENTS = 32;
    private static final double MAX_JS_PERFORMANCE_MS = 86400000.0;
    private static final String HTML = "<!doctype html><html><head>"
        + "<meta name='viewport' content='width=device-width,initial-scale=1,user-scalable=no'>"
        + "<meta http-equiv='Content-Security-Policy' content=\"default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'\">"
        + "<style>html,body{margin:0;height:100%;background:#fff;color:#000;}"
        + "button{display:block;box-sizing:border-box;width:100%;height:96px;margin:0;font:24px sans-serif;}"
        + "#panel{height:calc(100% - 96px);min-height:64px;background:#ff00ff;}</style></head>"
        + "<body><button id='button' type='button'>WEB: MAGENTA TO YELLOW</button><div id='panel'></div>"
        + "<script>'use strict';const button=document.getElementById('button'),panel=document.getElementById('panel');"
        + "button.addEventListener('click',()=>{const p=performance.now(),w=Date.now();"
        + "panel.style.backgroundColor='#ffff00';button.disabled=true;"
        + "OwnedInputTrial.event(0,p,w);requestAnimationFrame(()=>{"
        + "OwnedInputTrial.event(1,performance.now(),Date.now());requestAnimationFrame(()=>{"
        + "OwnedInputTrial.event(2,performance.now(),Date.now());});});},{once:true});</script></body></html>";
    private static final String READ_WEB_GEOMETRY = "(()=>{const b=document.getElementById('button').getBoundingClientRect(),"
        + "p=document.getElementById('panel').getBoundingClientRect();return JSON.stringify({"
        + "viewportWidth:innerWidth,viewportHeight:innerHeight,devicePixelRatio:devicePixelRatio,"
        + "button:{left:b.left,top:b.top,right:b.right,bottom:b.bottom},"
        + "panel:{left:p.left,top:p.top,right:p.right,bottom:p.bottom}});})()";

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService reportIo = Executors.newSingleThreadExecutor();
    private final JSONObject report = new JSONObject();
    private final JSONArray events = new JSONArray();
    private WebView web;
    private LinearLayout root;
    private Button nativeButton;
    private View nativePanel;
    private volatile boolean destroyed;
    private int eventCount;
    private int nextWebCode;
    private int queuedBridgeEvents;
    private boolean nativeTouchRecorded;
    private boolean nativeClicked;
    private boolean geometryReadRequested;
    private String lastGeometry;
    private long trialStartElapsedNanos;

    private static JSONObject clock() {
        try {
            return new JSONObject().put("wallEpochMs", System.currentTimeMillis())
                .put("uptimeMs", SystemClock.uptimeMillis())
                .put("elapsedRealtimeNanos", SystemClock.elapsedRealtimeNanos());
        } catch (Exception error) { throw new IllegalStateException(error); }
    }

    private JSONObject bounds(View view) throws Exception {
        int[] xy = new int[2];
        view.getLocationOnScreen(xy);
        return new JSONObject().put("screenLeft", xy[0]).put("screenTop", xy[1])
            .put("width", view.getWidth()).put("height", view.getHeight())
            .put("centerScreenX", xy[0] + view.getWidth() / 2.0)
            .put("centerScreenY", xy[1] + view.getHeight() / 2.0)
            .put("attached", view.isAttachedToWindow()).put("shown", view.isShown());
    }

    private void updateGeometry() {
        if (destroyed || root.getWidth() <= 0 || web.getHeight() <= 0) return;
        try {
            JSONObject geometry = new JSONObject().put("root", bounds(root))
                .put("nativeButton", bounds(nativeButton)).put("nativePanel", bounds(nativePanel))
                .put("webView", bounds(web)).put("density", getResources().getDisplayMetrics().density)
                .put("densityDpi", getResources().getDisplayMetrics().densityDpi);
            String signature = geometry.toString();
            if (!signature.equals(lastGeometry)) {
                lastGeometry = signature;
                report.put("nativeGeometry", geometry);
                record("layoutGeometry", clock(), null);
            }
        } catch (Exception error) { throw new IllegalStateException(error); }
    }

    private void record(String name, JSONObject at, JSONObject detail) {
        if (eventCount >= MAX_EVENTS) return;
        try {
            JSONObject row = new JSONObject().put("name", name).put("clock", at);
            if (detail != null) row.put("detail", detail);
            events.put(row);
            eventCount++;
            report.put("events", events).put("eventCount", eventCount)
                .put("nativeClicked", nativeClicked).put("webClickReceived", nextWebCode > 0)
                .put("nativeRequestedColor", nativeClicked ? "#00ff00" : "#0000ff")
                .put("webRequestedColor", nextWebCode > 0 ? "#ffff00" : "#ff00ff");
            final byte[] snapshot = report.toString().getBytes(StandardCharsets.UTF_8);
            // Serial atomic snapshots preserve event order without UI-thread disk IO.
            reportIo.execute(() -> {
                AtomicFile file = new AtomicFile(new File(getCacheDir(), REPORT_FILE));
                FileOutputStream output = null;
                try {
                    output = file.startWrite();
                    output.write(snapshot);
                    file.finishWrite(output);
                } catch (Exception error) {
                    if (output != null) file.failWrite(output);
                    android.util.Log.e("OwnedInputTrial", "Report snapshot write failed", error);
                }
            });
        } catch (Exception error) { throw new IllegalStateException(error); }
    }

    /** Only fixed numeric codes from the bundled, network-blocked HTML are accepted. */
    public final class EventBridge {
        @JavascriptInterface public void event(int code, double performanceMs, double wallEpochMs) {
            final JSONObject receivedAt = clock();
            if (destroyed || code < 0 || code > 2 || !Double.isFinite(performanceMs)
                    || !Double.isFinite(wallEpochMs) || performanceMs < 0
                    || performanceMs > MAX_JS_PERFORMANCE_MS || wallEpochMs < 1000000000000.0
                    || wallEpochMs > 10000000000000.0) return;
            synchronized (this) {
                if (destroyed || queuedBridgeEvents >= MAX_EVENTS) return;
                queuedBridgeEvents++;
            }
            main.post(() -> {
                if (destroyed || code != nextWebCode) return;
                nextWebCode++;
                try {
                    JSONObject detail = new JSONObject().put("code", code)
                        .put("jsPerformanceNowMs", performanceMs).put("jsWallEpochMs", wallEpochMs)
                        .put("mainHandledClock", clock());
                    record(code == 0 ? "webJsClick" : code == 1 ? "jsRAF1" : "jsRAF2", receivedAt, detail);
                } catch (Exception error) { throw new IllegalStateException(error); }
            });
        }
    }

    @Override public void onCreate(Bundle state) {
        final JSONObject createdAt = clock();
        super.onCreate(state);
        trialStartElapsedNanos = SystemClock.elapsedRealtimeNanos();
        // Keep ordinary system bars: immersive-mode education can cover the
        // native target on a fresh emulator and invalidate an input trial.
        root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);
        LinearLayout nativeArea = new LinearLayout(this);
        nativeArea.setOrientation(LinearLayout.VERTICAL);
        nativeButton = new Button(this);
        nativeButton.setText("NATIVE: BLUE TO GREEN");
        nativeButton.setAllCaps(false);
        nativeArea.addView(nativeButton, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
            Math.round(72 * getResources().getDisplayMetrics().density)));
        nativePanel = new View(this);
        nativePanel.setBackgroundColor(Color.BLUE);
        nativeArea.addView(nativePanel, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        root.addView(nativeArea, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        web = new WebView(this);
        root.addView(web, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        setContentView(root);
        nativeButton.setOnTouchListener((view, event) -> {
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN && !nativeTouchRecorded) {
                JSONObject at = clock();
                nativeTouchRecorded = true;
                try {
                    record("nativeTouchDown", at, new JSONObject().put("motionEventUptimeMs", event.getEventTime())
                        .put("rawX", event.getRawX()).put("rawY", event.getRawY()));
                } catch (Exception error) { throw new IllegalStateException(error); }
            }
            return false;
        });
        nativeButton.setOnClickListener(view -> {
            JSONObject at = clock();
            if (nativeClicked) return;
            nativeClicked = true;
            nativePanel.setBackgroundColor(Color.GREEN);
            nativeButton.setEnabled(false);
            record("nativeClick", at, null);
        });
        web.getSettings().setJavaScriptEnabled(true);
        web.getSettings().setBlockNetworkLoads(true);
        web.getSettings().setAllowFileAccess(false);
        web.getSettings().setAllowContentAccess(false);
        web.addJavascriptInterface(new EventBridge(), BRIDGE);
        web.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) { return true; }
            @Override public boolean shouldOverrideUrlLoading(WebView view, String url) { return true; }
            @Override public void onPageFinished(WebView view, String url) {
                if (destroyed || geometryReadRequested) return;
                geometryReadRequested = true;
                updateGeometry();
                view.evaluateJavascript(READ_WEB_GEOMETRY, value -> {
                    if (destroyed) return;
                    try {
                        Object decoded = new org.json.JSONTokener(value).nextValue();
                        JSONObject geometry = new JSONObject((String) decoded);
                        report.put("webCssGeometry", geometry);
                        int[] xy = new int[2];
                        web.getLocationOnScreen(xy);
                        double viewportWidth = geometry.getDouble("viewportWidth");
                        if (!Double.isFinite(viewportWidth) || viewportWidth <= 0) throw new IllegalStateException("Invalid owned viewport");
                        double scale = web.getWidth() / viewportWidth;
                        JSONObject targets = new JSONObject();
                        for (String name : new String[]{"button", "panel"}) {
                            JSONObject box = geometry.getJSONObject(name);
                            targets.put(name, new JSONObject()
                                .put("centerScreenX", xy[0] + (box.getDouble("left") + box.getDouble("right")) * scale / 2)
                                .put("centerScreenY", xy[1] + (box.getDouble("top") + box.getDouble("bottom")) * scale / 2));
                        }
                        report.put("webScreenTargets", targets).put("webCssToScreenScale", scale);
                        record("webGeometryReady", clock(), null);
                    } catch (Exception error) {
                        try { record("webGeometryUnavailable", clock(), new JSONObject().put("errorClass", error.getClass().getSimpleName())); }
                        catch (Exception nested) { throw new IllegalStateException(nested); }
                    }
                });
            }
        });
        root.addOnLayoutChangeListener((v, l, t, r, b, oldL, oldT, oldR, oldB) -> updateGeometry());
        try {
            PackageInfo provider = WebView.getCurrentWebViewPackage();
            report.put("schema", 1).put("reportFilename", REPORT_FILE).put("testOnly", true)
                .put("singleTrial", true).put("trialStartElapsedRealtimeNanos", trialStartElapsedNanos)
                .put("pid", android.os.Process.myPid()).put("eventCap", MAX_EVENTS)
                .put("callbackClocksArePixelCommit", false).put("layerChanges", false)
                .put("traceEnabled", false).put("pixelCopyEnabled", false).put("networkBlocked", true)
                .put("providerPackage", provider == null ? JSONObject.NULL : provider.packageName)
                .put("providerVersionName", provider == null ? JSONObject.NULL : provider.versionName)
                .put("providerVersionCode", provider == null ? JSONObject.NULL
                    : android.os.Build.VERSION.SDK_INT >= 28 ? provider.getLongVersionCode() : provider.versionCode);
        } catch (Exception error) { throw new IllegalStateException(error); }
        record("activityCreate", createdAt, null);
        web.loadDataWithBaseURL(null, HTML, "text/html", "UTF-8", null);
    }

    @Override protected void onDestroy() {
        destroyed = true;
        main.removeCallbacksAndMessages(null);
        record("activityDestroy", clock(), null);
        if (web != null) {
            web.removeJavascriptInterface(BRIDGE);
            ((ViewGroup) web.getParent()).removeView(web);
            web.destroy();
            web = null;
        }
        reportIo.shutdown();
        super.onDestroy();
    }
}
