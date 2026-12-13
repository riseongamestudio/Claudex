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
import java.io.File;
import java.io.FileOutputStream;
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
    private final String html="<!doctype html><html style='height:100%;margin:0;background:#00ffff'><body style='margin:0;color:#000;background:#00ffff;font:30px sans-serif'><h1>STATIC WEB 025</h1><div style='height:100px;background:#ff00ff;color:#000'>STATIC CONTROL</div><p>Independent Activity</p></body></html>";
    private void record(String name){
        try{
            JSONObject row=new JSONObject().put("name",name).put("wallEpochMs",System.currentTimeMillis()).put("uptimeMs",SystemClock.uptimeMillis()).put("pid",android.os.Process.myPid());
            if(web!=null)row.put("width",web.getWidth()).put("height",web.getHeight()).put("shown",web.isShown()).put("attached",web.isAttachedToWindow()).put("layer",web.getLayerType()).put("hardwareAccelerated",web.isHardwareAccelerated()).put("progress",web.getProgress());
            events.put(row);report.put("events",events);Files.write(new File(getCacheDir(),"android-startup-025-minimal.json").toPath(),report.toString().getBytes(StandardCharsets.UTF_8));
        }catch(Exception e){throw new RuntimeException(e);}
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
        record("activity-created-before-load");web.loadDataWithBaseURL(null,html,"text/html","UTF-8",null);
        for(long delay:new long[]{500,2000,5000,15000})main.postDelayed(()->record("scheduled-sample"),delay);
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
        if(pixelEnabled){
            try{report.put("pixelCopyDestroyed",true).put("pixelCopyRequestHadStarted",pixelRequested);}catch(Exception e){throw new RuntimeException(e);}
            pixelIo.shutdown(); // Accepted save work releases its bitmap in finally.
        }
        record("activity-destroyed");if(web!=null){web.destroy();web=null;}super.onDestroy();
    }
}
