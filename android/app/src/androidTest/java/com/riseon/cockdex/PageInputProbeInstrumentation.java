package com.riseon.cockdex;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Rect;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.webkit.WebView;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONObject;

/** Read-only page hooks; the external driver owns all actual Settings taps. */
public final class PageInputProbeInstrumentation extends Instrumentation {
    private static final String KEY = "__cockdexOwnedPageInputProbe20261213";
    private static final String ROOT_THREAD = "01a25481-72e8-7611-b936-d44aebb42d0e";
    private static final int REPORT_LIMIT = 64 * 1024;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final JSONObject report = new JSONObject();
    private final JSONArray transitions = new JSONArray();
    private WebView web;
    private long deadline;
    private long evaluationDeadline;
    private long ownerStamp;
    private boolean installAttempted;
    private boolean installed;
    private int pollIntervalMs = 200;
    private boolean sampleWindowPixels;
    private PageWindowPixelSampler windowSampler;
    private JSONObject windowBaselineGeometry;
    private Rect windowSampleRect;
    private boolean windowSampled;
    private volatile boolean closed;

    private static final class ProbeFailure extends RuntimeException {
        final String code;
        ProbeFailure(String code) { super(code);this.code = code; }
    }

    private static final String INSTALL = """
        (()=>{
          const key='__cockdexOwnedPageInputProbe20261213';
          const ownedDocument=document,ownedOrigin=location.origin;
          const routeMatches=()=>{const q=new URLSearchParams(location.hash.slice(1));
            return document===ownedDocument&&location.origin===ownedOrigin
              &&(q.get('s')||q.get('control'))==='01a25481-72e8-7611-b936-d44aebb42d0e';};
          if(!routeMatches())return {installed:false,routeMismatch:true};
          if(Object.prototype.hasOwnProperty.call(window,key))return {installed:false,collision:true};
          const p={owner:OWNER_STAMP,events:[],longTasks:[],raf:[],handlers:[],observer:null,
            domNodesInitial:document.getElementsByTagName('*').length,longTaskSupported:false};
          const finite=n=>Number.isFinite(n)&&Math.abs(n)<=1e14?n:0;
          const state=()=>({settingsOpen:!!document.getElementById('shell-settings-dialog')?.open,
            sidebarOpen:!!document.querySelector('.app-shell')?.classList.contains('sidebar-open')});
          const classify=e=>{
            const t=e.target instanceof Element?e.target:null,d=document.getElementById('shell-settings-dialog');
            if(t?.closest('#shell-settings'))return 'settingsButton';
            if(t?.closest('#sidebar-open'))return 'sidebarOpen';
            if(t?.closest('#sidebar-close'))return 'sidebarClose';
            if(t?.closest('#shell-settings-dialog .settings-heading button'))return 'settingsClose';
            if(d&&t===d){const r=d.getBoundingClientRect();
              return e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom?'settingsBackdrop':'settingsDialog';}
            if(t?.closest('#shell-settings-dialog'))return 'settingsDialog';
            return 'other';
          };
          const record=(phase,target,trusted,stamp)=>{
            if(!routeMatches()||p.events.length>=64)return;
            p.events.push({phase,target,isTrusted:!!trusted,eventTimeStamp:finite(stamp),
              performanceNowMs:finite(performance.now()),wallEpochMs:finite(Date.now()),...state()});
          };
          const listen=(type,capture,phase)=>{
            const fn=e=>{
              if(!routeMatches())return;
              const target=classify(e);record(phase,target,e.isTrusted,e.timeStamp);
              if(type==='click'&&capture&&p.events.length<64){
                p.raf.push(requestAnimationFrame(()=>{
                  record('raf1',target,e.isTrusted,e.timeStamp);
                  if(p.events.length<64)p.raf.push(requestAnimationFrame(()=>record('raf2',target,e.isTrusted,e.timeStamp)));
                }));
              }
            };
            document.addEventListener(type,fn,{capture,passive:true});p.handlers.push({type,fn,capture});
          };
          listen('pointerdown',true,'pointerDownCapture');listen('touchstart',true,'touchStartCapture');
          listen('click',true,'clickCapture');listen('click',false,'clickBubble');
          try{p.observer=new PerformanceObserver(list=>{if(!routeMatches())return;for(const e of list.getEntries()){
            if(p.longTasks.length<64&&Number.isFinite(e.startTime)&&e.startTime>=0
              &&Number.isFinite(e.duration)&&e.duration>=0&&e.duration<=30000)
              p.longTasks.push({startMs:e.startTime,durationMs:e.duration});
          }});p.observer.observe({type:'longtask',buffered:false});p.longTaskSupported=true;}catch(e){}
          p.read=full=>{
            if(!routeMatches())return {routeMismatch:true};
            const point=element=>{if(!element||!element.getClientRects().length)return null;
              for(let p=element;p;p=p.parentElement)
                if(p.getAnimations?.().some(a=>a.playState==='running'||a.pending))return null;
              const r=element.getBoundingClientRect();if(r.width<=0||r.height<=0)return null;
              const x=(r.left+r.right)/2,y=(r.top+r.bottom)/2;
              if(x<0||x>=innerWidth||y<0||y>=innerHeight)return null;
              return {x,y};};
            const dialog=document.getElementById('shell-settings-dialog');let outside=null;
            if(dialog?.open){const r=dialog.getBoundingClientRect();
              for(const [x,y] of [[8,8],[innerWidth-8,8],[8,innerHeight-8],[innerWidth-8,innerHeight-8]])
                if(x>=0&&y>=0&&(x<r.left||x>r.right||y<r.top||y>r.bottom)){outside={x,y};break;}}
            let windowProbe=null;
            if(WINDOW_SAMPLE_ENABLED){
              const width=Math.min(430,innerWidth-32),left=(innerWidth-width)/2;
              const css=getComputedStyle(dialog),rawColor=css.backgroundColor;
              const channels=rawColor.startsWith('rgb(')||rawColor.startsWith('rgba(')?rawColor.slice(rawColor.indexOf('(')+1,-1).split(',').map(Number):[];
              const color=(channels.length===3||channels.length===4&&channels[3]===1)&&channels.every(Number.isFinite)?channels.slice(0,3):null;
              const r=dialog.open?dialog.getBoundingClientRect():null;
              windowProbe={sampleLeftCss:left+4,sampleCenterYCss:innerHeight/2,
                viewportOffsetLeft:visualViewport?.offsetLeft||0,viewportOffsetTop:visualViewport?.offsetTop||0,
                viewportScale:visualViewport?.scale||1,expectedRgb:color,
                modal:r?{left:r.left,top:r.top,right:r.right,bottom:r.bottom,paddingLeft:parseFloat(css.paddingLeft),opacity:parseFloat(css.opacity),animating:dialog.getAnimations().some(a=>a.playState==='running'||a.pending)}:null};
            }
            return {...state(),performanceTimeOriginMs:finite(performance.timeOrigin),
              performanceNowMs:finite(performance.now()),wallEpochMs:finite(Date.now()),
              viewportWidth:finite(innerWidth),viewportHeight:finite(innerHeight),devicePixelRatio:finite(devicePixelRatio),
              ...(WINDOW_SAMPLE_ENABLED?{windowProbe}:{}),targets:{settingsButton:point(document.getElementById('shell-settings')),
                sidebarOpen:point(document.getElementById('sidebar-open')),settingsBackdrop:outside,
                settingsClose:point(document.querySelector('#shell-settings-dialog .settings-heading button'))},
              ...(full?{events:p.events.slice(0,64),longTasks:p.longTasks.slice(0,64),
                domNodesInitial:p.domNodesInitial,longTaskSupported:p.longTaskSupported}:{})};
          };
          window[key]=p;return {installed:true,collision:false};
        })()
        """;

    private JSONObject clock() throws Exception {
        return new JSONObject().put("wallEpochMs", System.currentTimeMillis())
            .put("uptimeMs", SystemClock.uptimeMillis())
            .put("elapsedRealtimeNanos", SystemClock.elapsedRealtimeNanos());
    }

    private JSONObject eval(String script, boolean cleanup) throws Exception {
        long budget = cleanup ? 3000 : Math.min(3000, Math.min(deadline, evaluationDeadline) - SystemClock.uptimeMillis());
        if (budget <= 0) throw new ProbeFailure("probeDeadline");
        CountDownLatch done = new CountDownLatch(1);
        String[] result = {null};
        Throwable[] failure = {null};
        main.post(() -> {
            if (closed && !cleanup) { done.countDown(); return; }
            try {
                web.evaluateJavascript(script, value -> { result[0] = value; done.countDown(); });
            } catch (Throwable error) { failure[0] = error; done.countDown(); }
        });
        if (!done.await(budget, TimeUnit.MILLISECONDS)) throw new ProbeFailure("evaluationTimeout");
        if (failure[0] != null || result[0] == null) throw new ProbeFailure("evaluationUnavailable");
        return new JSONObject(result[0]);
    }

    private JSONObject state(boolean full) throws Exception {
        final long dispatchedAt = SystemClock.uptimeMillis();
        JSONObject value = eval("(()=>{const p=window['" + KEY + "'];return p&&p.owner===" + ownerStamp
            + "?p.read(" + full + "):{probeMissing:true};})()", false);
        final long returnedAt = SystemClock.uptimeMillis();
        if (sampleWindowPixels) value.put("javaEvalInterval", new JSONObject()
            .put("dispatchUptimeMs", dispatchedAt).put("callbackObservedUptimeMs", returnedAt));
        if (value.optBoolean("probeMissing")) throw new ProbeFailure("probeMissing");
        if (value.optBoolean("routeMismatch")) throw new ProbeFailure("routeMismatch");
        long geometryBudget = Math.min(3000, Math.min(deadline, evaluationDeadline) - SystemClock.uptimeMillis());
        if (geometryBudget <= 0) throw new ProbeFailure("probeDeadline");
        CountDownLatch done = new CountDownLatch(1);
        main.post(() -> {
            try {
                int[] xy = new int[2];web.getLocationOnScreen(xy);
                double width = value.optDouble("viewportWidth", 0);
                if (width <= 0 || !Double.isFinite(width)) throw new IllegalStateException("invalidViewport");
                double scale = web.getWidth() / width;
                JSONObject points = value.getJSONObject("targets");
                for (String label : new String[]{"settingsButton", "sidebarOpen", "settingsBackdrop", "settingsClose"}) {
                    JSONObject point = points.optJSONObject(label);
                    if (point != null) point.put("screenX", xy[0] + point.getDouble("x") * scale)
                        .put("screenY", xy[1] + point.getDouble("y") * scale);
                }
                value.put("nativeWebScreenLeft", xy[0]).put("nativeWebScreenTop", xy[1])
                    .put("nativeWebWidth", web.getWidth()).put("nativeWebHeight", web.getHeight())
                    .put("cssToNativeScale", scale).put("javaClock", clock());
                if (sampleWindowPixels) {
                    int[] inside = new int[2];web.getLocationInWindow(inside);
                    value.put("nativeWebWindowLeft", inside[0]).put("nativeWebWindowTop", inside[1]);
                }
            } catch (Exception error) { value.remove("targets"); }
            finally { done.countDown(); }
        });
        if (!done.await(geometryBudget, TimeUnit.MILLISECONDS))
            throw new ProbeFailure("nativeGeometryTimeout");
        return value;
    }

    private void prepareWindowSampler(Activity activity, JSONObject initial) throws Exception {
        JSONObject p = initial.getJSONObject("windowProbe");
        if (p.getDouble("viewportScale") != 1 || p.getDouble("viewportOffsetLeft") != 0
                || p.getDouble("viewportOffsetTop") != 0) throw new ProbeFailure("unsupportedVisualViewport");
        double scale = initial.getDouble("cssToNativeScale");
        int x = (int) Math.round(p.getDouble("sampleLeftCss") * scale);
        int y = (int) Math.round(p.getDouble("sampleCenterYCss") * scale) - 16;
        if (x < 0 || y < 0 || x + 32 > initial.getInt("nativeWebWidth")
                || y + 32 > initial.getInt("nativeWebHeight")) throw new ProbeFailure("invalidWindowTile");
        windowSampleRect = new Rect(x, y, x + 32, y + 32);
        Rect inWindow = new Rect(windowSampleRect), onScreen = new Rect(windowSampleRect);
        inWindow.offset(initial.getInt("nativeWebWindowLeft"), initial.getInt("nativeWebWindowTop"));
        onScreen.offset(initial.getInt("nativeWebScreenLeft"), initial.getInt("nativeWebScreenTop"));
        windowBaselineGeometry = initial;
        windowSampler = new PageWindowPixelSampler(this, activity, web, inWindow, onScreen,
            Math.min(deadline, SystemClock.uptimeMillis() + 30000));
        report.put("windowPixelBaseline", windowSampler.captureBaseline());
    }

    private int validateWindowTile(JSONObject current) throws Exception {
        for (String field : new String[]{"nativeWebScreenLeft", "nativeWebScreenTop", "nativeWebWindowLeft",
                "nativeWebWindowTop", "nativeWebWidth", "nativeWebHeight", "viewportWidth", "viewportHeight", "cssToNativeScale"})
            if (current.getDouble(field) != windowBaselineGeometry.getDouble(field)) throw new ProbeFailure("windowGeometryChanged");
        JSONObject p = current.getJSONObject("windowProbe"), m = p.getJSONObject("modal");
        if (m.optBoolean("animating") || m.getDouble("opacity") != 1) throw new ProbeFailure("windowModalNotSettled");
        if (p.getDouble("viewportScale") != 1 || p.getDouble("viewportOffsetLeft") != 0
                || p.getDouble("viewportOffsetTop") != 0) throw new ProbeFailure("visualViewportChanged");
        double scale = current.getDouble("cssToNativeScale");
        double left = windowSampleRect.left / scale, right = windowSampleRect.right / scale;
        double top = windowSampleRect.top / scale, bottom = windowSampleRect.bottom / scale;
        if (!(left >= m.getDouble("left") + 2 && right <= m.getDouble("left") + m.getDouble("paddingLeft") - 1
                && top >= m.getDouble("top") + 24 && bottom <= m.getDouble("bottom") - 24))
            throw new ProbeFailure("windowTileNotBlankModalPadding");
        JSONArray rgb = p.getJSONArray("expectedRgb");
        if (rgb.length() != 3) throw new ProbeFailure("invalidExpectedWindowColor");
        return Color.rgb(rgb.getInt(0), rgb.getInt(1), rgb.getInt(2));
    }

    private void status(String stage, JSONObject value) throws Exception {
        Bundle result = new Bundle();
        result.putString("probe_json", new JSONObject().put("stage", stage).put("state", value).toString());
        sendStatus(1, result);
    }

    @Override public void onCreate(Bundle arguments) {
        super.onCreate(arguments);
        // A second fixed cadence tests whether frequent geometry reads perturb
        // presentation. Arbitrary timings are not accepted by this fixture.
        if (arguments != null && "6000".equals(arguments.getString("probe_poll_ms"))) pollIntervalMs = 6000;
        sampleWindowPixels = arguments != null && "1".equals(arguments.getString("probe_window_pixels"));
        start();
    }

    @Override public void onStart() {
        ActivityMonitor monitor = addMonitor(MainActivity.class.getName(), null, false);
        deadline = SystemClock.uptimeMillis() + 60000;
        evaluationDeadline = deadline;
        ownerStamp = SystemClock.uptimeMillis();
        try {
            report.put("startedClock", clock()).put("pollIntervalMs", pollIntervalMs).put("windowPixelsRequested", sampleWindowPixels).put("messagesSent", 0).put("answersSent", 0)
                .put("appHandlersPatched", false).put("domStyleChanged", false).put("pixelCommitMeasured", false);
            getTargetContext().startActivity(new Intent(getTargetContext(), MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            Activity activity = monitor.waitForActivityWithTimeout(15000);
            if (activity == null) throw new ProbeFailure("activityUnavailable");
            CountDownLatch found = new CountDownLatch(1);
            main.post(() -> {
                try { Field field = activity.getClass().getDeclaredField("web");field.setAccessible(true);web = (WebView) field.get(activity); }
                catch (Exception ignored) {} finally { found.countDown(); }
            });
            if (!found.await(3, TimeUnit.SECONDS) || web == null) throw new ProbeFailure("ownedWebUnavailable");
            String paired = getTargetContext().getSharedPreferences("cockpit", 0).getString("paired_server_id", "");
            if (paired.isEmpty()) throw new ProbeFailure("pairingRequired");
            // Reuse the existing notification route; no request answer or draft is created.
            getTargetContext().startActivity(new Intent(getTargetContext(), MainActivity.class)
                .setAction("com.riseon.cockdex.OPEN_REQUEST")
                .setData(new Uri.Builder().scheme("cockdex").authority("request").appendPath(paired)
                    .appendPath(ROOT_THREAD).appendPath("task-complete-page-input-probe").build())
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            long loadDeadline = Math.min(deadline, SystemClock.uptimeMillis() + 15000);
            evaluationDeadline = loadDeadline;
            boolean loaded = false;
            while (SystemClock.uptimeMillis() < loadDeadline) {
                JSONObject ready = eval("(()=>({loaded:document.readyState==='complete'&&!!document.getElementById('shell-settings')"
                    + "&&!!document.getElementById('sidebar-open')&&!!document.querySelector('.detail-scroll')"
                    + "&&!document.getElementById('boot-feedback')&&(()=>{const q=new URLSearchParams(location.hash.slice(1));return (q.get('s')||q.get('control'))==='" + ROOT_THREAD + "';})()"
                    + "&&!!document.querySelector('.control-composer textarea:not(:disabled)')}))()", false);
                if (ready.optBoolean("loaded")) { loaded = true;break; }
                SystemClock.sleep(Math.min(200, Math.max(0, loadDeadline - SystemClock.uptimeMillis())));
            }
            if (!loaded) throw new ProbeFailure("pageNotReady");
            evaluationDeadline = deadline;
            installAttempted = true;
            JSONObject installation = eval(INSTALL.replace("OWNER_STAMP", Long.toString(ownerStamp))
                .replace("WINDOW_SAMPLE_ENABLED", Boolean.toString(sampleWindowPixels)), false);
            installed = installation.optBoolean("installed");
            if (installation.optBoolean("routeMismatch")) throw new ProbeFailure("routeMismatch");
            if (!installed) throw new ProbeFailure("namespaceCollision");
            JSONObject initial = state(false);
            if (initial.optBoolean("settingsOpen")) throw new ProbeFailure("settingsInitiallyOpen");
            if (sampleWindowPixels) prepareWindowSampler(activity, initial);
            report.put("readyClock", clock());status("READY", initial);
            boolean sawOpen = false, completed = false;
            String previous = "";
            long pollDeadline = Math.min(deadline, SystemClock.uptimeMillis() + 30000);
            evaluationDeadline = pollDeadline;
            while (SystemClock.uptimeMillis() < pollDeadline) {
                JSONObject current = state(false);
                boolean open = current.optBoolean("settingsOpen");
                JSONObject modalSample = current.optJSONObject("windowProbe");
                JSONObject modalGeometry = modalSample == null ? null : modalSample.optJSONObject("modal");
                if (open && sampleWindowPixels && !windowSampled && modalGeometry != null
                        && !modalGeometry.optBoolean("animating") && modalGeometry.optDouble("opacity") == 1) {
                    if (pollDeadline - SystemClock.uptimeMillis() < 4500) throw new ProbeFailure("insufficientWindowSamplingPhaseBudget");
                    windowSampled = true;
                    report.put("windowOpenRead", current);
                    report.put("windowPixelObservation", windowSampler.observeOpen(validateWindowTile(current)));
                    JSONObject after = state(false); // Revalidate route/document and geometry before accepting the tile result.
                    validateWindowTile(after);
                    report.put("windowPixelPostValidated", true);
                    status("WINDOW_SAMPLE_DONE", after);
                    current = after;
                }
                // State can change before a sliding drawer's target is visible.
                // Publish settled target changes even when open flags stay equal.
                String signature = open + ":" + current.optBoolean("sidebarOpen")
                    + ":" + current.optJSONObject("targets");
                if (!signature.equals(previous)) {
                    previous = signature;
                    if (transitions.length() < 24) transitions.put(current);
                    status("STATE", current);
                }
                if (open) sawOpen = true;
                else if (sawOpen) { completed = true;break; }
                SystemClock.sleep(Math.min(pollIntervalMs, Math.max(0, pollDeadline - SystemClock.uptimeMillis())));
            }
            report.put("completed", completed).put("settingsOpenedObserved", sawOpen)
                .put("outcome", completed ? "settingsOpenedThenClosed" : "observationDeadline");
        } catch (Throwable error) {
            try {
                report.put("completed", false).put("errorClass", error.getClass().getSimpleName());
                if (error instanceof ProbeFailure) report.put("errorCode", ((ProbeFailure) error).code);
            }
            catch (Exception ignored) {}
        } finally {
            if (windowSampler != null) try { report.put("windowPixelRetirement", windowSampler.retire()); } catch (Exception ignored) {}
            evaluationDeadline = deadline;
            if (installed) try { report.put("finalState", state(true)); } catch (Exception ignored) {}
            closed = true;
            boolean cleaned = !installAttempted;
            if (web != null && installAttempted) try {
                JSONObject cleanup = eval("(()=>{const key='" + KEY + "',p=window[key];"
                    + "if(!p)return {cleaned:true};if(p.owner!==" + ownerStamp + ")return {cleaned:false};"
                    + "for(const h of p.handlers)document.removeEventListener(h.type,h.fn,h.capture);"
                    + "p.observer?.disconnect();for(const id of p.raf)cancelAnimationFrame(id);delete window[key];return {cleaned:true};})()", true);
                cleaned = cleanup.optBoolean("cleaned");
            } catch (Exception ignored) {}
            removeMonitor(monitor);
            try { report.put("transitions", transitions).put("cleanupConfirmed", cleaned).put("finishedClock", clock()); }
            catch (Exception ignored) {}
            String json = report.toString();
            if (json.getBytes(StandardCharsets.UTF_8).length > REPORT_LIMIT)
                json = "{\"completed\":false,\"reportLimitExceeded\":true,\"cleanupConfirmed\":" + cleaned + "}";
            Bundle result = new Bundle();result.putString("probe_json", json);finish(0, result);
        }
    }
}
