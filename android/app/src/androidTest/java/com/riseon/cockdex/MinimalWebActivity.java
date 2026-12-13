package com.riseon.cockdex;

import android.app.Activity;
import android.os.Bundle;
import android.os.Handler;
import android.os.SystemClock;
import android.view.View;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import org.json.JSONArray;
import org.json.JSONObject;

/** Independent static-HTML test Activity; optional software layer is test-only. */
public final class MinimalWebActivity extends Activity {
    private WebView web;
    private final JSONObject report=new JSONObject();
    private final JSONArray events=new JSONArray();
    private final Handler main=new Handler();
    private final String html="<!doctype html><html style='height:100%;margin:0;background:#00ffff'><body style='margin:0;color:#000;background:#00ffff;font:30px sans-serif'><h1>STATIC WEB 025</h1><div style='height:100px;background:#ff00ff;color:#000'>STATIC CONTROL</div><p>Independent Activity</p></body></html>";
    private void record(String name){
        try{
            JSONObject row=new JSONObject().put("name",name).put("wallEpochMs",System.currentTimeMillis()).put("uptimeMs",SystemClock.uptimeMillis()).put("pid",android.os.Process.myPid());
            if(web!=null)row.put("width",web.getWidth()).put("height",web.getHeight()).put("shown",web.isShown()).put("attached",web.isAttachedToWindow()).put("layer",web.getLayerType()).put("hardwareAccelerated",web.isHardwareAccelerated()).put("progress",web.getProgress());
            events.put(row);report.put("events",events);Files.write(new File(getCacheDir(),"android-startup-025-minimal.json").toPath(),report.toString().getBytes(StandardCharsets.UTF_8));
        }catch(Exception e){throw new RuntimeException(e);}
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
    }
    @Override protected void onResume(){super.onResume();record("activity-resumed");}
    @Override protected void onPause(){record("activity-paused");super.onPause();}
    @Override protected void onDestroy(){main.removeCallbacksAndMessages(null);record("activity-destroyed");if(web!=null){web.destroy();web=null;}super.onDestroy();}
}
