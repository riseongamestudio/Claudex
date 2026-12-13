package com.riseon.cockdex;

import android.app.Activity;
import android.app.Instrumentation;
import android.graphics.Bitmap;
import android.graphics.Rect;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.SystemClock;
import android.view.PixelCopy;
import android.view.Window;
import android.webkit.WebView;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.zip.CRC32;
import org.json.JSONArray;
import org.json.JSONObject;

/** Test-only, numeric tile sampler. Neither callback nor copy establishes presentation. */
final class PageWindowPixelSampler {
    private static final int TILE = 32;
    // This trial distinguishes two verified dark, opaque CSS surfaces, not arbitrary colors.
    private static final int COLOR_TOLERANCE = 3;
    private final Instrumentation instrumentation;
    private final Activity activity;
    private final WebView web;
    private final Window window;
    private final Rect inWindow, onScreen;
    private final long globalDeadline;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final HandlerThread copyThread = new HandlerThread("OwnedWindowPixelCallbacks");
    private final Handler copyCallbacks;
    private final Object lock = new Object();
    private final JSONObject report = new JSONObject();
    private final JSONArray samples = new JSONArray();
    private volatile boolean retired;
    private String geometry;
    private Stats baseline;
    private int expectedArgb;
    private int windowRequests, screenshotRequests, pendingPixels, pendingScreenshots;
    private int latePixelCallbacks, lateScreenshots;
    private boolean expectedReady, visualPending;
    private boolean copyQuitRequested;
    private Thread screenshotWorker;
    private long phaseDeadline;

    PageWindowPixelSampler(Instrumentation instrumentation, Activity activity, WebView web,
            Rect inWindow, Rect onScreen, long deadline) {
        if (inWindow.width() != TILE || inWindow.height() != TILE
                || onScreen.width() != TILE || onScreen.height() != TILE)
            throw new IllegalArgumentException("tileMustBe32PhysicalPixels");
        this.instrumentation = instrumentation;this.activity = activity;this.web = web;
        this.window = activity.getWindow();this.inWindow = new Rect(inWindow);this.onScreen = new Rect(onScreen);
        globalDeadline = deadline;phaseDeadline = deadline;
        copyThread.start();copyCallbacks = new Handler(copyThread.getLooper());
    }

    private static JSONObject clock() throws Exception {
        return new JSONObject().put("wallEpochMs", System.currentTimeMillis())
            .put("uptimeMs", SystemClock.uptimeMillis())
            .put("elapsedRealtimeNanos", SystemClock.elapsedRealtimeNanos());
    }

    private long remaining() { return Math.min(globalDeadline, phaseDeadline) - SystemClock.uptimeMillis(); }
    private void checkLive() {
        if (retired) throw new IllegalStateException("samplerRetired");
        if (remaining() <= 0) throw new IllegalStateException("samplerDeadline");
    }

    private static final class Stats {
        final int[] mean = new int[3], minimum = {255,255,255}, maximum = new int[3];
        final long digest;
        Stats(Bitmap bitmap, Rect rect) {
            int[] pixels = new int[TILE * TILE];bitmap.getPixels(pixels, 0, TILE, rect.left, rect.top, TILE, TILE);
            long[] totals = new long[3];CRC32 crc = new CRC32();
            for (int pixel : pixels) {
                crc.update(pixel >>> 24);crc.update(pixel >>> 16);crc.update(pixel >>> 8);crc.update(pixel);
                for (int c=0;c<3;c++) {
                    int value = (pixel >>> (16-c*8)) & 255;
                    totals[c] += value;minimum[c] = Math.min(minimum[c], value);maximum[c] = Math.max(maximum[c], value);
                }
            }
            for (int c=0;c<3;c++) mean[c] = (int)(totals[c] / pixels.length);
            digest = crc.getValue();
        }
        boolean flat() { for (int c=0;c<3;c++) if (maximum[c]-minimum[c] > 2 * COLOR_TOLERANCE) return false;return true; }
        boolean near(int[] rgb) { for (int c=0;c<3;c++) if (Math.abs(mean[c]-rgb[c]) > COLOR_TOLERANCE) return false;return true; }
        JSONObject json() throws Exception {
            return new JSONObject().put("meanRgb", new JSONArray(mean)).put("minRgb", new JSONArray(minimum))
                .put("maxRgb", new JSONArray(maximum)).put("crc32", digest).put("flat", flat());
        }
    }

    private String classify(Stats value) {
        if (value == null || !value.flat()) return "unknown";
        if (expectedReady && value.near(new int[]{(expectedArgb>>>16)&255,(expectedArgb>>>8)&255,expectedArgb&255})) return "openColor";
        if (baseline != null && value.near(baseline.mean)) return "baseline";
        return "unknown";
    }

    private JSONObject nativeGeometry() throws Exception {
        if (activity.getWindow() != window || activity.isFinishing() || activity.isDestroyed()
                || !activity.hasWindowFocus() || !web.hasWindowFocus() || !web.isAttachedToWindow() || !web.isShown())
            throw new IllegalStateException("nativeOwnershipOrFocusDrift");
        int[] iw = new int[2], sc = new int[2];web.getLocationInWindow(iw);web.getLocationOnScreen(sc);
        Rect webWindow = new Rect(iw[0],iw[1],iw[0]+web.getWidth(),iw[1]+web.getHeight());
        Rect webScreen = new Rect(sc[0],sc[1],sc[0]+web.getWidth(),sc[1]+web.getHeight());
        if (!webWindow.contains(inWindow) || !webScreen.contains(onScreen)
                || inWindow.left-iw[0] != onScreen.left-sc[0] || inWindow.top-iw[1] != onScreen.top-sc[1])
            throw new IllegalStateException("tileGeometryMismatch");
        JSONObject value = new JSONObject().put("webInWindow", new JSONArray(iw)).put("webOnScreen", new JSONArray(sc))
            .put("webWidth",web.getWidth()).put("webHeight",web.getHeight())
            .put("decorWidth",window.getDecorView().getWidth()).put("decorHeight",window.getDecorView().getHeight())
            .put("webScrollX",web.getScrollX()).put("webScrollY",web.getScrollY())
            .put("displayId",web.getDisplay()==null?-1:web.getDisplay().getDisplayId())
            .put("rotation",activity.getWindowManager().getDefaultDisplay().getRotation())
            .put("densityDpi",activity.getResources().getDisplayMetrics().densityDpi);
        String signature = value.toString();
        synchronized(lock) {
            if (geometry == null) { geometry = signature;report.put("nativeGeometry",value); }
            else if (!geometry.equals(signature)) throw new IllegalStateException("nativeGeometryDrift");
        }
        return value;
    }

    private void addSample(JSONObject sample) {
        synchronized(lock) { samples.put(sample); }
    }
    private void maybeQuitCopyThread() {
        synchronized(lock) { if (retired && pendingPixels == 0 && !copyQuitRequested) { copyQuitRequested=true;copyThread.quitSafely(); } }
    }

    private static final class CopySlot {
        final Bitmap bitmap = Bitmap.createBitmap(TILE,TILE,Bitmap.Config.ARGB_8888);
        final AtomicBoolean released = new AtomicBoolean();
        final CountDownLatch done = new CountDownLatch(1);
        volatile boolean cancelled;
        volatile Stats stats;
        volatile Throwable failure;
    }

    private Stats copyWindow(String label) throws Exception {
        checkLive();
        synchronized(lock) {
            if (pendingPixels != 0 || ++windowRequests > 8) throw new IllegalStateException("copyRequestBound");
            pendingPixels++;
        }
        CopySlot slot = new CopySlot();
        JSONObject sample = new JSONObject().put("kind","window").put("label",label).put("queuedClock",clock());
        main.post(() -> {
            try {
                if (retired || slot.cancelled || remaining() <= 0) throw new IllegalStateException("retiredBeforeCopyRequest");
                nativeGeometry();sample.put("requestClock",clock());
                if (retired || slot.cancelled) throw new IllegalStateException("retiredBeforeCopyRequest");
                PixelCopy.request(window,inWindow,slot.bitmap,status -> {
                    try {
                        sample.put("callbackClock",clock()).put("status",status);
                        if (!retired && !slot.cancelled && status == PixelCopy.SUCCESS) {
                            slot.stats = new Stats(slot.bitmap,new Rect(0,0,TILE,TILE));
                            sample.put("tile",slot.stats.json()).put("classification",classify(slot.stats));
                        } else if (status != PixelCopy.SUCCESS) slot.failure = new IllegalStateException("pixelCopyStatus");
                        if (retired || slot.cancelled) { synchronized(lock) { latePixelCallbacks++; } }
                        else addSample(sample);
                    } catch (Throwable error) { slot.failure = error; }
                    finally { releaseSlot(slot); }
                },copyCallbacks);
            } catch (Throwable error) {
                slot.failure = error;
                try { sample.put("requestFailureClass",error.getClass().getSimpleName());if (!retired) addSample(sample); }
                catch (Exception ignored) {}
                releaseSlot(slot);
            }
        });
        long budget = Math.min(500,remaining());
        if (budget <= 0 || !slot.done.await(budget,TimeUnit.MILLISECONDS)) {
            slot.cancelled = true;retired = true;
            addSample(new JSONObject().put("kind","window").put("label",label).put("observationTimeout",true).put("clock",clock()));
            maybeQuitCopyThread();throw new IllegalStateException("pixelCopyObservationTimeout");
        }
        if (slot.failure != null || slot.stats == null) throw new IllegalStateException("pixelCopyUnavailable");
        return slot.stats;
    }

    private void releaseSlot(CopySlot slot) {
        if (!slot.released.compareAndSet(false,true)) return;
        slot.bitmap.recycle();
        synchronized(lock) { pendingPixels--; }
        slot.done.countDown();maybeQuitCopyThread();
    }

    private Stats copyScreenshot() throws Exception {
        checkLive();
        synchronized(lock) {
            if (++screenshotRequests > 1) throw new IllegalStateException("screenshotRequestBound");
            pendingScreenshots++;
        }
        CountDownLatch done = new CountDownLatch(1);Stats[] value = {null};Throwable[] failure = {null};
        JSONObject sample = new JSONObject().put("kind","composedScreenshot");
        Thread worker = new Thread(() -> {
            Bitmap bitmap = null;
            try {
                sample.put("requestClock",clock());bitmap = instrumentation.getUiAutomation().takeScreenshot();
                sample.put("returnClock",clock());
                if (bitmap == null) throw new IllegalStateException("screenshotUnavailable");
                if (!new Rect(0,0,bitmap.getWidth(),bitmap.getHeight()).contains(onScreen)) throw new IllegalStateException("screenshotGeometryMismatch");
                if (!retired) {
                    value[0] = new Stats(bitmap,onScreen);
                    sample.put("tile",value[0].json()).put("classification",classify(value[0]));addSample(sample);
                }
            } catch (Throwable error) { failure[0] = error; }
            finally {
                if (bitmap != null) bitmap.recycle();
                synchronized(lock) { pendingScreenshots--;if (retired) lateScreenshots++; }
                done.countDown();
            }
        },"OwnedOneComposedScreenshot");
        worker.setDaemon(true);synchronized(lock) { screenshotWorker=worker; }worker.start();
        long budget = Math.min(1500,remaining());
        if (budget <= 0 || !done.await(budget,TimeUnit.MILLISECONDS)) {
            retired = true;
            addSample(new JSONObject().put("kind","composedScreenshot").put("observationTimeout",true).put("clock",clock()));
            maybeQuitCopyThread();throw new IllegalStateException("screenshotObservationTimeout");
        }
        if (failure[0] != null || value[0] == null) throw new IllegalStateException("screenshotUnavailable");
        return value[0];
    }

    private boolean due(long start,long offset,String label) throws Exception {
        checkLive();long target = start+offset,now = SystemClock.uptimeMillis();
        if (now < target) SystemClock.sleep(Math.max(0,Math.min(target-now,remaining())));
        checkLive();
        if (SystemClock.uptimeMillis() > target+100) {
            addSample(new JSONObject().put("kind","skipped").put("label",label).put("clock",clock()));return false;
        }
        return true;
    }

    JSONObject captureBaseline() throws Exception {
        baseline = copyWindow("baseline");
        synchronized(lock) { report.put("baselineFlat",baseline.flat()).put("baselineClock",clock()); }
        return snapshot();
    }

    JSONObject observeOpen(int expectedArgb) throws Exception {
        if (baseline == null || !baseline.flat()) throw new IllegalStateException("baselineMissingOrMixed");
        if ((expectedArgb>>>24) != 255) throw new IllegalArgumentException("expectedColorMustBeOpaque");
        this.expectedArgb = expectedArgb;expectedReady = true;
        int[] rgb = {(expectedArgb>>>16)&255,(expectedArgb>>>8)&255,expectedArgb&255};
        int separation = 0;for (int c=0;c<3;c++) separation=Math.max(separation,Math.abs(baseline.mean[c]-rgb[c]));
        // Disjoint +/-3 classes are predeclared before runtime; mixed/ambiguous color stays unknown.
        if (separation <= 2 * COLOR_TOLERANCE) throw new IllegalStateException("baselineNotDistinguishable");
        long start = SystemClock.uptimeMillis();phaseDeadline = Math.min(globalDeadline,start+4000);
        synchronized(lock) { report.put("openObservedClock",clock()).put("expectedRgb",new JSONArray(rgb))
            .put("meanColorTolerance",COLOR_TOLERANCE).put("baselineMaxChannelSeparation",separation); }
        for (long offset : new long[]{0,250,750}) if (due(start,offset,"pre"+offset)) copyWindow("pre"+offset);
        // The one composed capture is bracketed by Window copies; it is not atomic.
        if (SystemClock.uptimeMillis() < start+1000) SystemClock.sleep(Math.max(0,Math.min(start+1000-SystemClock.uptimeMillis(),remaining())));
        Stats before = copyWindow("sandwichBefore"), screen = copyScreenshot(), after = copyWindow("sandwichAfter");
        String a=classify(before),b=classify(screen),c=classify(after);
        if (a.equals("openColor") && c.equals("openColor")) {
            synchronized(lock) { report.put("outcome",b.equals("openColor")?"windowAndScreenOpen":b.equals("baseline")?"windowScreenMismatch":"screenUnclassified"); }
            return snapshot();
        }
        if (!(a.equals("baseline") && b.equals("baseline") && c.equals("baseline"))) {
            synchronized(lock) { report.put("outcome","unclassifiedSandwich"); }return snapshot();
        }
        long earliest = start+1250;
        if (SystemClock.uptimeMillis() < earliest) SystemClock.sleep(Math.max(0,Math.min(earliest-SystemClock.uptimeMillis(),remaining())));
        if (SystemClock.uptimeMillis() >= start+3000) {
            synchronized(lock) { report.put("outcome","visualInterventionSkippedLate"); }return snapshot();
        }
        CountDownLatch visual = new CountDownLatch(1);
        AtomicBoolean visualCompleted = new AtomicBoolean();
        AtomicBoolean visualFailed = new AtomicBoolean();
        synchronized(lock) { visualPending = true;report.put("visualIntervention",true); }
        main.post(() -> {
            if (retired || remaining() <= 0 || SystemClock.uptimeMillis() >= start+3000) {
                synchronized(lock) { visualPending=false; }
                visualFailed.set(true);visual.countDown();return;
            }
            try {
                nativeGeometry();synchronized(lock) { report.put("visualRequestClock",clock()); }
                web.postVisualStateCallback(start,new WebView.VisualStateCallback() {
                    @Override public void onComplete(long id) {
                        synchronized(lock) {
                            visualPending = false;
                            if (!retired) try { report.put("visualCallbackClock",clock());visualCompleted.set(true); } catch (Exception ignored) {}
                        }
                        visual.countDown();
                    }
                });
            } catch (Exception error) {
                synchronized(lock) { visualPending = false; }
                visualFailed.set(true);
                visual.countDown();
            }
        });
        long wait = Math.min(remaining(),start+3500-SystemClock.uptimeMillis());
        if (wait>0 && visual.await(wait,TimeUnit.MILLISECONDS) && visualCompleted.get()
                && SystemClock.uptimeMillis()<start+3500) copyWindow("postVisualCallback");
        if (visualFailed.get()) throw new IllegalStateException("visualRequestUnavailable");
        if (due(start,3500,"post3500")) copyWindow("post3500");
        synchronized(lock) { report.put("outcome","explicitVisualInterventionObserved"); }
        return snapshot();
    }

    private JSONObject snapshot() throws Exception {
        synchronized(lock) {
            report.put("samples",samples).put("windowRequests",windowRequests).put("screenshotRequests",screenshotRequests)
                .put("pendingPixels",pendingPixels).put("pendingScreenshots",pendingScreenshots)
                .put("latePixelCallbacksDrained",latePixelCallbacks).put("lateScreenshotsDrained",lateScreenshots)
                .put("visualCallbackPending",visualPending).put("retired",retired)
                .put("copyCallbackQuitRequested",copyQuitRequested).put("copyCallbackThreadAlive",copyThread.isAlive())
                .put("screenshotThreadAlive",screenshotWorker!=null&&screenshotWorker.isAlive())
                .put("tileWidth",TILE).put("tileHeight",TILE).put("pixelCommitMeasured",false)
                .put("inWindow",new JSONArray(new int[]{inWindow.left,inWindow.top,inWindow.right,inWindow.bottom}))
                .put("onScreen",new JSONArray(new int[]{onScreen.left,onScreen.top,onScreen.right,onScreen.bottom}));
            return new JSONObject(report.toString());
        }
    }

    JSONObject retire() {
        retired = true;maybeQuitCopyThread();
        try { return snapshot(); } catch (Exception error) { return new JSONObject(); }
    }
}
