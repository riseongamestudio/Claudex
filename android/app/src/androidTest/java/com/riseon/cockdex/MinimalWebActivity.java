package com.riseon.cockdex;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.Rect;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.PixelCopy;
import android.view.View;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.webkit.TracingConfig;
import android.webkit.TracingController;
import java.io.File;
import java.io.FileOutputStream;
import java.io.OutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONObject;

/** Independent static-HTML test Activity; optional software layer is test-only. */
public final class MinimalWebActivity extends Activity {
    private WebView web;
    private final JSONObject report=new JSONObject();
    private final JSONArray events=new JSONArray();
    private final Handler main=new Handler();
    private Handler pixelResultMain;
    private ExecutorService pixelIo;
    private volatile boolean pixelDestroyed;
    private boolean pixelEnabled;
    private boolean pixelRequested;
    private Handler traceResultMain;
    private ExecutorService traceIo;
    private TracingController traceController;
    private boolean ownTraceActive,traceStopAccepted;
    private String traceFailure;
    private String traceFilename;
    private final String html="<!doctype html><html style='height:100%;margin:0;background:#00ffff'><body style='margin:0;color:#000;background:#00ffff;font:30px sans-serif'><h1>STATIC WEB 025</h1><div style='height:100px;background:#ff00ff;color:#000'>STATIC CONTROL</div><p>Independent Activity</p></body></html>";
    private void record(String name){
        try{
            JSONObject row=new JSONObject().put("name",name).put("wallEpochMs",System.currentTimeMillis()).put("uptimeMs",SystemClock.uptimeMillis()).put("pid",android.os.Process.myPid());
            if(web!=null)row.put("width",web.getWidth()).put("height",web.getHeight()).put("shown",web.isShown()).put("attached",web.isAttachedToWindow()).put("layer",web.getLayerType()).put("hardwareAccelerated",web.isHardwareAccelerated()).put("progress",web.getProgress());
            events.put(row);report.put("events",events);Files.write(new File(getCacheDir(),"android-startup-025-minimal.json").toPath(),report.toString().getBytes(StandardCharsets.UTF_8));
        }catch(Exception e){throw new RuntimeException(e);}
    }
    private JSONObject traceClock()throws Exception{
        return new JSONObject().put("wallEpochMs",System.currentTimeMillis()).put("uptimeMs",SystemClock.uptimeMillis())
            .put("elapsedRealtimeNanos",SystemClock.elapsedRealtimeNanos()).put("pid",android.os.Process.myPid());
    }
    private boolean startOwnedTrace(){
        try{
            traceController=TracingController.getInstance();
            if(traceController.isTracing()){
                report.put("webViewTraceBlocked","already-tracing");record("webview-trace-blocked");return false;
            }
            traceResultMain=new Handler(Looper.getMainLooper());traceIo=Executors.newSingleThreadExecutor();
            traceFilename="android-startup-026-webview-trace-"+android.os.Process.myPid()+".json";
            report.put("webViewTraceStartRequest",traceClock()).put("webViewTraceFilename",traceFilename)
                .put("webViewTraceByteCap",64L*1024*1024).put("webViewTraceStopDelayMs",15000);
            traceController.start(new TracingConfig.Builder().addCategories(
                TracingConfig.CATEGORIES_ANDROID_WEBVIEW|TracingConfig.CATEGORIES_RENDERING)
                .setTracingMode(TracingConfig.RECORD_UNTIL_FULL).build());
            ownTraceActive=true;report.put("webViewTraceStarted",traceClock());record("webview-trace-started");
            main.postDelayed(()->stopOwnedTrace("15s-deadline"),15000);
            return true;
        }catch(Exception e){
            traceFailure=e.getClass().getSimpleName();
            // A rejected start did not grant ownership of any existing trace.
            if(!ownTraceActive&&traceIo!=null)traceIo.shutdown();
            try{report.put("webViewTraceStartError",traceFailure);record("webview-trace-start-error");}
            catch(Exception nested){throw new RuntimeException(nested);}
            return false;
        }
    }
    private final class BoundedTraceStream extends OutputStream{
        private static final long LIMIT=64L*1024*1024;
        private FileOutputStream output;
        private long received,stored;
        private boolean truncated,closed;
        private String writeFailure;
        @Override public void write(int value)throws IOException{write(new byte[]{(byte)value},0,1);}
        @Override public void write(byte[] bytes,int offset,int length)throws IOException{
            if(closed)throw new IOException("Trace stream closed");
            received+=length;
            int keep=(int)Math.min(length,Math.max(0,LIMIT-stored));
            if(keep<length)truncated=true;
            // Discard excess bytes without throwing: the provider must still be
            // able to deliver its terminal close callback after reaching the cap.
            if(keep>0&&writeFailure==null)try{
                if(output==null)output=new FileOutputStream(new File(getCacheDir(),traceFilename));
                output.write(bytes,offset,keep);stored+=keep;
            }catch(IOException e){writeFailure=e.getClass().getSimpleName();}
        }
        @Override public void close(){
            if(closed)return;closed=true;
            if(output!=null)try{output.close();}catch(IOException e){writeFailure=e.getClass().getSimpleName();}
            final long doneWall=System.currentTimeMillis(),doneUptime=SystemClock.uptimeMillis(),doneElapsed=SystemClock.elapsedRealtimeNanos();
            traceResultMain.post(()->{
                try{
                    boolean ready=traceStopAccepted&&traceFailure==null&&writeFailure==null&&!truncated&&stored>0;
                    report.put("webViewTraceFileClosed",new JSONObject().put("ready",ready).put("truncated",truncated)
                        .put("receivedBytes",received).put("storedBytes",stored).put("filename",traceFilename)
                        .put("errorClass",writeFailure==null?JSONObject.NULL:writeFailure)
                        .put("wallEpochMs",doneWall).put("uptimeMs",doneUptime).put("elapsedRealtimeNanos",doneElapsed));
                    record("webview-trace-file-closed");
                }catch(Exception e){throw new RuntimeException(e);}
            });
            traceIo.shutdown(); // Only after the provider's terminal close.
        }
    }
    private void stopOwnedTrace(String reason){
        if(!ownTraceActive)return;
        ownTraceActive=false;
        BoundedTraceStream output=new BoundedTraceStream();
        try{
            report.put("webViewTraceStopRequest",traceClock().put("reason",reason));record("webview-trace-stop-requested");
            traceStopAccepted=traceController.stop(output,traceIo);
            report.put("webViewTraceStopAccepted",traceStopAccepted);record("webview-trace-stop-returned");
            if(!traceStopAccepted){traceFailure="stop-not-tracing";traceIo.execute(output::close);}
        }catch(Exception e){
            traceFailure=e.getClass().getSimpleName();
            try{report.put("webViewTraceStopError",traceFailure);record("webview-trace-stop-error");}
            catch(Exception nested){throw new RuntimeException(nested);}
            traceIo.execute(output::close);
        }
    }
    private JSONObject pixelGeometry()throws Exception{
        int[] inWindow=new int[2],onScreen=new int[2],decorScreen=new int[2];
        web.getLocationInWindow(inWindow);web.getLocationOnScreen(onScreen);
        View decor=getWindow().getDecorView();decor.getLocationOnScreen(decorScreen);
        Rect visible=new Rect(),displayFrame=new Rect();web.getGlobalVisibleRect(visible);decor.getWindowVisibleDisplayFrame(displayFrame);
        JSONObject geometry=new JSONObject().put("webLocationInWindow",new JSONArray(inWindow))
            .put("webLocationOnScreen",new JSONArray(onScreen)).put("decorLocationOnScreen",new JSONArray(decorScreen))
            .put("webWidth",web.getWidth()).put("webHeight",web.getHeight())
            .put("decorWidth",decor.getWidth()).put("decorHeight",decor.getHeight())
            .put("webGlobalVisibleRect",visible.toShortString()).put("windowVisibleDisplayFrame",displayFrame.toShortString())
            .put("windowFlags",getWindow().getAttributes().flags).put("densityDpi",getResources().getDisplayMetrics().densityDpi);
        if(android.os.Build.VERSION.SDK_INT>=30)geometry.put("windowMetricsBounds",getWindowManager().getCurrentWindowMetrics().getBounds().toShortString());
        return geometry;
    }
    private void requestPixelCopy(){
        if(pixelDestroyed||web==null)return;
        Bitmap bitmap=null;
        try{
            int width=web.getWidth(),height=web.getHeight();int[] location=new int[2];web.getLocationInWindow(location);
            if(width<=0||height<=0||((long)width)*height>16777216)throw new IllegalStateException("Invalid bounded WebView dimensions");
            Rect source=new Rect(location[0],location[1],location[0]+width,location[1]+height);
            bitmap=Bitmap.createBitmap(width,height,Bitmap.Config.ARGB_8888);
            final Bitmap owned=bitmap;
            final String filename="android-startup-025-pixel-copy-"+android.os.Process.myPid()+".png";
            final long requestedAt=SystemClock.uptimeMillis();
            report.put("pixelCopyRequest",new JSONObject().put("wallEpochMs",System.currentTimeMillis()).put("uptimeMs",requestedAt)
                .put("sourceRectInWindow",source.toShortString()).put("bitmapWidth",width).put("bitmapHeight",height)
                .put("geometry",pixelGeometry()).put("filename",filename));
            pixelRequested=true;record("pixel-copy-requested");
            PixelCopy.request(getWindow(),source,owned,status->{
                // PixelCopy has no cancellation API. A retired Activity leaves
                // this main-looper callback alive only to release its bitmap.
                if(pixelDestroyed){owned.recycle();return;}
                try{
                    report.put("pixelCopyResult",new JSONObject().put("status",status).put("successCode",PixelCopy.SUCCESS)
                        .put("wallEpochMs",System.currentTimeMillis()).put("uptimeMs",SystemClock.uptimeMillis())
                        .put("elapsedMs",SystemClock.uptimeMillis()-requestedAt).put("geometry",pixelGeometry()));
                    record("pixel-copy-finished");
                    if(status!=PixelCopy.SUCCESS){owned.recycle();return;}
                    // Encode/write off the UI thread; never wait for it there.
                    pixelIo.execute(()->{
                        String failure=null;
                        try(FileOutputStream output=new FileOutputStream(new File(getCacheDir(),filename))){
                            if(!owned.compress(Bitmap.CompressFormat.PNG,100,output))throw new IllegalStateException("PNG compression failed");
                        }catch(Exception e){failure=e.getClass().getSimpleName();}
                        finally{owned.recycle();}
                        final String saveFailure=failure;
                        if(!pixelDestroyed)main.post(()->{
                            if(pixelDestroyed)return;
                            try{report.put("pixelCopySave",new JSONObject().put("saved",saveFailure==null)
                                .put("errorClass",saveFailure==null?JSONObject.NULL:saveFailure).put("filename",filename));record("pixel-copy-file-finished");}
                            catch(Exception e){throw new RuntimeException(e);}
                        });
                    });
                }catch(Exception e){if(!owned.isRecycled())owned.recycle();throw new RuntimeException(e);}
            },pixelResultMain);
        }catch(Exception e){
            if(bitmap!=null&&!bitmap.isRecycled())bitmap.recycle();
            try{report.put("pixelCopyRequestError",e.getClass().getSimpleName());record("pixel-copy-request-error");}
            catch(Exception nested){throw new RuntimeException(nested);}
        }
    }
    @Override public void onCreate(Bundle state){
        super.onCreate(state);
        boolean softwareLayer=getIntent().getBooleanExtra("qa_software_layer",false);
        boolean traceRequested=getIntent().getBooleanExtra("qa_webview_trace",false);
        int traceStartDelay=getIntent().getIntExtra("qa_webview_trace_start_delay_ms",0);
        if(traceRequested&&traceStartDelay!=0&&traceStartDelay!=6000){
            try{report.put("webViewTraceBlocked","invalid-start-delay");record("webview-trace-blocked");}
            catch(Exception e){throw new RuntimeException(e);}
            finish();return;
        }
        if(traceRequested&&(softwareLayer||getIntent().getBooleanExtra("qa_pixel_copy",false))){
            try{report.put("webViewTraceBlocked","mutually-exclusive-opt-ins");record("webview-trace-blocked");}
            catch(Exception e){throw new RuntimeException(e);}
            finish();return;
        }
        try{report.put("html",html).put("independentActivity",true).put("backend",false).put("layerChanges",softwareLayer).put("requestedLayer",softwareLayer?"software":"default").put("rendererSettingsChanges",false).put("provider",String.valueOf(WebView.getCurrentWebViewPackage()));}catch(Exception e){throw new RuntimeException(e);}
        web=new WebView(this);
        if(softwareLayer)web.setLayerType(View.LAYER_TYPE_SOFTWARE,null);
        setContentView(web);
        web.setWebViewClient(new WebViewClient(){
            @Override public void onPageStarted(WebView v,String url,android.graphics.Bitmap icon){record("page-started");}
            @Override public void onPageCommitVisible(WebView v,String url){
                record("page-commit-visible");
                if(android.os.Build.VERSION.SDK_INT>=29&&v.isHardwareAccelerated())v.getViewTreeObserver().registerFrameCommitCallback(()->record("frame-commit-after-page-commit"));
                v.postVisualStateCallback(2512,new WebView.VisualStateCallback(){@Override public void onComplete(long id){record("visual-state-complete");}});
            }
            @Override public void onPageFinished(WebView v,String url){record("page-finished");}
            @Override public boolean onRenderProcessGone(WebView v,android.webkit.RenderProcessGoneDetail detail){record("render-process-gone");return false;}
        });
        record("activity-created-before-load");
        if(traceRequested){
            try{report.put("webViewTraceStartDelayMs",traceStartDelay);}catch(Exception e){throw new RuntimeException(e);}
            if(traceStartDelay==0&&!startOwnedTrace()){finish();return;}
        }
        web.loadDataWithBaseURL(null,html,"text/html","UTF-8",null);
        for(long delay:new long[]{500,2000,5000,15000})main.postDelayed(()->record("scheduled-sample"),delay);
        if(traceRequested&&traceStartDelay==6000){
            long deadline=SystemClock.uptimeMillis()+traceStartDelay;
            try{report.put("webViewTraceStartIntentDeadline",new JSONObject().put("uptimeMs",deadline)
                .put("wallEpochMs",System.currentTimeMillis()+traceStartDelay));record("webview-trace-start-scheduled");}
            catch(Exception e){throw new RuntimeException(e);}
            main.postAtTime(()->{if(!pixelDestroyed&&!startOwnedTrace())finish();},deadline);
        }
        if(getIntent().getBooleanExtra("qa_pixel_copy",false)){
            pixelEnabled=true;pixelResultMain=new Handler(Looper.getMainLooper());pixelIo=Executors.newSingleThreadExecutor();
            try{report.put("pixelCopyOptIn",true).put("pixelCopyDelayMs",20000);}catch(Exception e){throw new RuntimeException(e);}
            main.postDelayed(this::requestPixelCopy,20000);
        }
    }
    @Override protected void onResume(){super.onResume();record("activity-resumed");}
    @Override protected void onPause(){record("activity-paused");super.onPause();}
    @Override protected void onDestroy(){
        pixelDestroyed=true;main.removeCallbacksAndMessages(null);
        stopOwnedTrace("activity-destroyed");
        if(pixelEnabled){
            try{report.put("pixelCopyDestroyed",true).put("pixelCopyRequestHadStarted",pixelRequested);}catch(Exception e){throw new RuntimeException(e);}
            pixelIo.shutdown(); // Accepted save work releases its bitmap in finally.
        }
        record("activity-destroyed");if(web!=null){web.destroy();web=null;}super.onDestroy();
    }
}
