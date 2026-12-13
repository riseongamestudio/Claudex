package com.riseon.cockdex;

import android.accessibilityservice.AccessibilityService;
import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Rect;
import android.graphics.Color;
import android.os.Bundle;
import android.os.Process;
import android.os.SystemClock;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.view.WindowManager;
import android.view.Gravity;
import android.webkit.WebView;
import android.widget.FrameLayout;
import android.widget.TextView;
import java.io.File;
import java.io.FileOutputStream;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONObject;

/** Test-only startup/resume diagnosis; explicit draw actions are recorded separately. */
final class StartupResumeFixture {
    private final Instrumentation owner;
    private final boolean hostDriven;
    private Activity activity;
    private WebView web;
    private ViewGroup root;
    private final JSONObject report=new JSONObject();
    private final JSONArray stages=new JSONArray();
    private final long began=SystemClock.uptimeMillis();
    private int windowDrawCount, explicitInvalidations;
    private int explicitLayoutRequests;
    private int visibilityHandoffs;
    private WebView staticControl;
    private TextView nativeControl;
    private int detachReattachments;
    private boolean contentVisibilityOverride;
    private int originalLayer;
    private boolean originalLayerCaptured;
    private int layerChangeCount;
    private boolean originalLayerRestored;
    private final JSONArray layerActions=new JSONArray();
    private long lastWindowDrawUptime;
    private final ViewTreeObserver.OnDrawListener windowDrawListener=()->{windowDrawCount++;lastWindowDrawUptime=SystemClock.uptimeMillis();};
    StartupResumeFixture(Instrumentation value){this(value,false);}
    StartupResumeFixture(Instrumentation value,boolean host){owner=value;hostDriven=host;}
    private Object field(String name)throws Exception{
        Field f=MainActivity.class.getDeclaredField(name);f.setAccessible(true);return f.get(activity);
    }
    private JSONObject geometry(View v)throws Exception{
        Rect rect=new Rect();boolean visible=v.getGlobalVisibleRect(rect);
        return new JSONObject().put("class",v.getClass().getSimpleName()).put("width",v.getWidth()).put("height",v.getHeight())
            .put("shown",v.isShown()).put("alpha",v.getAlpha()).put("visibility",v.getVisibility())
            .put("attached",v.isAttachedToWindow()).put("hardwareAccelerated",v.isHardwareAccelerated())
            .put("layer",v.getLayerType()).put("globalVisible",visible).put("rect",rect.toShortString());
    }
    private void record(String name)throws Exception{
        JSONObject row=new JSONObject().put("name",name).put("atUptimeMs",SystemClock.uptimeMillis())
            .put("elapsedMs",SystemClock.uptimeMillis()-began).put("pid",Process.myPid()).put("activityIdentity",System.identityHashCode(activity));
        owner.runOnMainSync(()->{try{
            row.put("resumed",field("resumed")).put("navigationGeneration",field("navigationGeneration"))
                .put("loadingOverlay",field("loadingOverlay")!=null).put("windowFocus",activity.hasWindowFocus())
                .put("web",geometry(web)).put("webIdentity",System.identityHashCode(web)).put("root",geometry(root)).put("progress",web.getProgress()).put("contentHeight",web.getContentHeight());
            row.put("windowTreeDrawCount",windowDrawCount).put("lastWindowTreeDrawUptimeMs",lastWindowDrawUptime);
            row.put("windowFlags",activity.getWindow().getAttributes().flags).put("flagSecure",(activity.getWindow().getAttributes().flags&WindowManager.LayoutParams.FLAG_SECURE)!=0);
            try{row.put("contentSensitivity",View.class.getMethod("getContentSensitivity").invoke(web));}catch(Exception e){row.put("contentSensitivityAvailable",false);}
            String saved=owner.getTargetContext().getSharedPreferences("cockpit",0).getString("server_url","");
            try{row.put("urlMatchesSavedOrigin",ServerAddress.sameOrigin(ServerAddress.parse(web.getUrl()),ServerAddress.parse(saved)));}catch(Exception e){row.put("urlMatchesSavedOrigin",false);}
            JSONArray children=new JSONArray();for(int n=0;n<root.getChildCount();n++)children.put(geometry(root.getChildAt(n)));row.put("rootChildren",children);
            if(staticControl!=null)row.put("staticControl",geometry(staticControl)).put("staticProgress",staticControl.getProgress());
        }catch(Exception e){throw new RuntimeException(e);}});
        if(!hostDriven){
            Bitmap image=owner.getUiAutomation().takeScreenshot();if(image==null)throw new IllegalStateException("Screenshot unavailable");
            String file="android-startup-025-fixture-"+name+".png";
            try(FileOutputStream out=new FileOutputStream(new File(owner.getTargetContext().getCacheDir(),file))){image.compress(Bitmap.CompressFormat.PNG,100,out);}image.recycle();row.put("screenshot",file);
        }
        stages.put(row);flush();
    }
    private void flush()throws Exception{report.put("stages",stages).put("originalLayerCaptured",originalLayerCaptured).put("originalLayer",originalLayer).put("layerChanges",layerChangeCount>0).put("layerChangeCount",layerChangeCount).put("originalLayerRestored",originalLayerRestored).put("explicitLayerActions",layerActions);Files.write(new File(owner.getTargetContext().getCacheDir(),hostDriven?"android-startup-025-host-fixture.json":"android-startup-025-fixture.json").toPath(),report.toString().getBytes(StandardCharsets.UTF_8));}
    private void setLayerOnly(int requested,String name)throws Exception{
        JSONObject action=new JSONObject().put("name",name).put("kind","web.setLayerType-only").put("requestedLayer",requested).put("issuedUptimeMs",SystemClock.uptimeMillis());
        owner.runOnMainSync(()->{try{int before=web.getLayerType();web.setLayerType(requested,null);int after=web.getLayerType();if(before!=after)layerChangeCount++;originalLayerRestored=originalLayerCaptured&&after==originalLayer;action.put("beforeLayer",before).put("afterLayer",after).put("completedUptimeMs",SystemClock.uptimeMillis());}catch(Exception e){throw new RuntimeException(e);}});
        layerActions.put(action);
    }
    private static String hashText(String value)throws Exception{
        byte[] bytes=MessageDigest.getInstance("SHA-256").digest(value.getBytes(StandardCharsets.UTF_8));StringBuilder out=new StringBuilder();for(byte b:bytes)out.append(String.format(java.util.Locale.ROOT,"%02x",b&255));return out.toString();
    }
    private JSONObject readonlyLayerProbe()throws Exception{
        JSONObject value=evalJson("JSON.stringify({ready:document.readyState,visibility:document.visibilityState,hasShell:!!document.querySelector('.app-shell'),hasBoot:!!document.querySelector('#boot-feedback'),documentEpoch:performance.timeOrigin,html:document.documentElement.outerHTML,text:document.body?.innerText||'',viewport:{w:innerWidth,h:innerHeight}})");
        if(value.optBoolean("completed")&&value.has("dom")){JSONObject dom=value.getJSONObject("dom");String html=dom.getString("html"),text=dom.getString("text");dom.remove("html");dom.remove("text");dom.put("htmlSha256",hashText(html)).put("textSha256",hashText(text)).put("htmlLength",html.length()).put("textLength",text.length());}
        return value;
    }
    private JSONObject evalOnce()throws Exception{
        String script="JSON.stringify({ready:document.readyState,visibility:document.visibilityState,hasBoot:!!document.querySelector('#boot-feedback'),hasShell:!!document.querySelector('.app-shell'),nodes:document.querySelectorAll('*').length,bodyTextLength:document.body?.innerText.length,viewport:{w:innerWidth,h:innerHeight},paint:performance.getEntriesByType('paint').map(e=>({name:e.name,startTime:e.startTime})),now:performance.now()})";
        return evalJson(script);
    }
    private JSONObject evalStyle()throws Exception{
        String script="JSON.stringify((()=>{const d=e=>{if(!e)return null;const s=getComputedStyle(e),r=e.getBoundingClientRect();return{tag:e.tagName,id:e.id,classes:String(e.className).slice(0,120),bg:s.backgroundColor,color:s.color,display:s.display,visibility:s.visibility,opacity:s.opacity,rect:{x:r.x,y:r.y,w:r.width,h:r.height}}};return{ready:document.readyState,visibility:document.visibilityState,boot:!!document.querySelector('#boot-feedback'),nodes:document.querySelectorAll('*').length,bodyTextLength:document.body?.innerText.length,bgVariable:getComputedStyle(document.body).getPropertyValue('--bg'),html:d(document.documentElement),body:d(document.body),shell:d(document.querySelector('.app-shell')),center:d(document.elementFromPoint(innerWidth/2,innerHeight/2)),viewport:{w:innerWidth,h:innerHeight},now:performance.now()}})())";
        return evalJson(script);
    }
    private JSONObject evalAncestors()throws Exception{
        String script="JSON.stringify((()=>{const d=(e,p)=>{if(!e)return null;const s=getComputedStyle(e,p),r=e.getBoundingClientRect();return{tag:e.tagName,id:e.id,classes:String(e.className).slice(0,180),pseudo:p||null,bg:s.backgroundColor,color:s.color,webkitTextFillColor:s.webkitTextFillColor,display:s.display,visibility:s.visibility,opacity:s.opacity,filter:s.filter,transform:s.transform,clipPath:s.clipPath,clip:s.clip,overflow:s.overflow,contentVisibility:s.contentVisibility,contain:s.contain,position:s.position,zIndex:s.zIndex,rect:{x:r.x,y:r.y,w:r.width,h:r.height}}};const center=document.elementFromPoint(innerWidth/2,innerHeight/2),a=[];for(let e=center;e;e=e.parentElement)a.push(d(e));return{ready:document.readyState,visibility:document.visibilityState,boot:!!document.querySelector('#boot-feedback'),nodes:document.querySelectorAll('*').length,bodyTextLength:document.body?.innerText.length,documentEpoch:performance.timeOrigin,urlPath:location.pathname,hashLength:location.hash.length,html:d(document.documentElement),body:d(document.body),shell:d(document.querySelector('.app-shell')),centerAncestors:a,htmlBefore:d(document.documentElement,'::before'),htmlAfter:d(document.documentElement,'::after'),bodyBefore:d(document.body,'::before'),bodyAfter:d(document.body,'::after'),activeViewTransitionSupported:'activeViewTransition'in document,activeViewTransition:!!document.activeViewTransition,viewTransitionGroup:d(document.documentElement,'::view-transition-group(root)'),viewTransitionOld:d(document.documentElement,'::view-transition-old(root)'),viewTransitionNew:d(document.documentElement,'::view-transition-new(root)'),viewport:{w:innerWidth,h:innerHeight},now:performance.now()}})())";
        return evalJson(script);
    }
    private JSONObject evalJson(String script)throws Exception{
        String[] value={null};CountDownLatch done=new CountDownLatch(1);long start=SystemClock.uptimeMillis();
        owner.runOnMainSync(()->web.evaluateJavascript(script,result->{value[0]=result;done.countDown();}));
        boolean complete=done.await(5,TimeUnit.SECONDS);
        JSONObject result=new JSONObject().put("completed",complete).put("durationMs",SystemClock.uptimeMillis()-start);
        if(complete&&value[0]!=null){Object parsed=new org.json.JSONTokener(value[0]).nextValue();result.put("dom",new JSONObject(String.valueOf(parsed)));}
        return result;
    }
    void run(){
        Instrumentation.ActivityMonitor monitor=owner.addMonitor(MainActivity.class.getName(),null,false);
        try{
            owner.getTargetContext().startActivity(new Intent(owner.getTargetContext(),MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            activity=monitor.waitForActivityWithTimeout(15000);if(activity==null)throw new IllegalStateException("Activity unavailable");
            owner.runOnMainSync(()->{try{web=(WebView)field("web");root=(ViewGroup)field("root");originalLayer=web.getLayerType();originalLayerCaptured=true;originalLayerRestored=true;}catch(Exception e){throw new RuntimeException(e);}});
            report.put("provider",String.valueOf(WebView.getCurrentWebViewPackage()));
            if(hostDriven){
                owner.runOnMainSync(()->web.getViewTreeObserver().addOnDrawListener(windowDrawListener));
                File command=new File(owner.getTargetContext().getCacheDir(),"android-startup-025-command");
                command.delete();record("host-ready-beforejs");JSONArray evaluations=new JSONArray();report.put("evaluations",evaluations);JSONArray actions=new JSONArray();report.put("explicitDrawActions",actions);
                long deadline=SystemClock.uptimeMillis()+90000;boolean evaluated=false;
                while(SystemClock.uptimeMillis()<deadline){
                    if(command.isFile()){
                        String instruction=new String(Files.readAllBytes(command.toPath()),StandardCharsets.UTF_8).trim();command.delete();
                        if("finish".equals(instruction)){report.put("completed",true);return;}
                        if("layer-software".equals(instruction)){setLayerOnly(View.LAYER_TYPE_SOFTWARE,"software");record("layer-software-issued");}
                        if("layer-restore".equals(instruction)){if(!originalLayerCaptured)throw new IllegalStateException("Original layer unavailable");setLayerOnly(originalLayer,"restore");record("layer-restore-issued");}
                        if(instruction.matches("layer-probe:[a-z0-9-]+")){JSONObject probes=report.optJSONObject("readonlyLayerProbes");if(probes==null){probes=new JSONObject();report.put("readonlyLayerProbes",probes);}String name=instruction.substring(12);probes.put(name,readonlyLayerProbe());record("layer-probe-"+name);}
                        if("content-visible".equals(instruction)){
                            report.put("contentVisibilityOverride",evalJson("JSON.stringify((()=>{window.__startup025Content=[...document.querySelectorAll('article')].map(e=>({e,v:e.style.getPropertyValue('content-visibility'),p:e.style.getPropertyPriority('content-visibility')}));const before=window.__startup025Content.map(x=>getComputedStyle(x.e).contentVisibility);window.__startup025Content.forEach(x=>x.e.style.setProperty('content-visibility','visible','important'));return{count:before.length,beforeAuto:before.filter(x=>x==='auto').length,afterVisible:window.__startup025Content.filter(x=>getComputedStyle(x.e).contentVisibility==='visible').length,documentEpoch:performance.timeOrigin}})())"));contentVisibilityOverride=true;record("content-visible-issued");
                        }
                        if("content-revert".equals(instruction)){
                            report.put("contentVisibilityRevert",evalJson("JSON.stringify((()=>{const a=window.__startup025Content||[];a.forEach(x=>{if(x.v)x.e.style.setProperty('content-visibility',x.v,x.p);else x.e.style.removeProperty('content-visibility')});delete window.__startup025Content;return{restored:a.length,auto:a.filter(x=>getComputedStyle(x.e).contentVisibility==='auto').length,documentEpoch:performance.timeOrigin}})())"));contentVisibilityOverride=false;record("content-revert-issued");
                        }
                        if("ancestors".equals(instruction)){report.put("readonlyAncestorProbe",evalAncestors());record("ancestor-probe-complete");}
                        if("controls".equals(instruction)){
                            owner.runOnMainSync(()->{
                                nativeControl=new TextView(activity);nativeControl.setText("NATIVE CONTROL 025");nativeControl.setTextSize(22);nativeControl.setTextColor(Color.BLACK);nativeControl.setBackgroundColor(Color.YELLOW);nativeControl.setGravity(Gravity.CENTER);
                                root.addView(nativeControl,new FrameLayout.LayoutParams(-1,150,Gravity.TOP));
                                staticControl=new WebView(activity);staticControl.setBackgroundColor(Color.CYAN);root.addView(staticControl,new FrameLayout.LayoutParams(-1,400,Gravity.BOTTOM));
                                staticControl.loadDataWithBaseURL(null,"<html><body style='margin:0;background:#00ffff;color:#000;font-size:30px'><h1>STATIC WEB 025</h1><div style='background:#ff00ff;height:100px'>STATIC CONTROL</div></body></html>","text/html","UTF-8",null);
                            });record("controls-added");
                        }
                        if("remove-controls".equals(instruction)){
                            owner.runOnMainSync(()->{if(staticControl!=null){root.removeView(staticControl);staticControl.destroy();staticControl=null;}if(nativeControl!=null){root.removeView(nativeControl);nativeControl=null;}});record("controls-removed");
                        }
                        if("reattach".equals(instruction)){
                            JSONObject action=new JSONObject().put("kind","original-remove-add-same-parent-index-layoutparams-only").put("issuedUptimeMs",SystemClock.uptimeMillis());
                            owner.runOnMainSync(()->{int index=root.indexOfChild(web);ViewGroup.LayoutParams params=web.getLayoutParams();root.removeView(web);root.addView(web,index,params);detachReattachments++;});actions.put(action);record("reattach-issued");
                        }
                        if("after-ancestors".equals(instruction)){report.put("readonlyAncestorAfterProbe",evalAncestors());record("after-ancestor-probe-complete");}
                        if("style".equals(instruction)){
                            report.put("readonlyStyleProbe",evalStyle());record("style-probe-complete");
                        }
                        if("visibility-handoff".equals(instruction)){
                            JSONObject action=new JSONObject().put("kind","INVISIBLE-visual-state-callback-VISIBLE-only").put("issuedUptimeMs",SystemClock.uptimeMillis());
                            CountDownLatch callback=new CountDownLatch(1);long[] callbackAt={0};
                            owner.runOnMainSync(()->{visibilityHandoffs++;web.setVisibility(View.INVISIBLE);web.postVisualStateCallback(2502,new WebView.VisualStateCallback(){@Override public void onComplete(long id){callbackAt[0]=SystemClock.uptimeMillis();web.setVisibility(View.VISIBLE);callback.countDown();}});});
                            action.put("callbackCompleted",callback.await(5,TimeUnit.SECONDS)).put("callbackUptimeMs",callbackAt[0]);actions.put(action);record("visibility-handoff-issued");
                        }
                        if("web-layout".equals(instruction)){
                            JSONObject action=new JSONObject().put("kind","web.requestLayout-only").put("issuedUptimeMs",SystemClock.uptimeMillis());
                            owner.runOnMainSync(()->{explicitLayoutRequests++;web.requestLayout();});actions.put(action);record("web-layout-issued");
                        }
                        if("root-layout".equals(instruction)){
                            JSONObject action=new JSONObject().put("kind","root.requestLayout-only").put("issuedUptimeMs",SystemClock.uptimeMillis());
                            owner.runOnMainSync(()->{explicitLayoutRequests++;root.requestLayout();});actions.put(action);record("root-layout-issued");
                        }
                        if("invalidate".equals(instruction)){
                            JSONObject action=new JSONObject().put("kind","web.invalidate-only").put("issuedUptimeMs",SystemClock.uptimeMillis());
                            owner.runOnMainSync(()->{explicitInvalidations++;web.invalidate();});actions.put(action);record("invalidate-issued");
                        }
                        if("visual-invalidate".equals(instruction)){
                            JSONObject action=new JSONObject().put("kind","visual-state-then-postInvalidateOnAnimation-only").put("issuedUptimeMs",SystemClock.uptimeMillis());
                            CountDownLatch callback=new CountDownLatch(1);long[] callbackAt={0};
                            owner.runOnMainSync(()->web.postVisualStateCallback(2501,new WebView.VisualStateCallback(){@Override public void onComplete(long id){callbackAt[0]=SystemClock.uptimeMillis();explicitInvalidations++;web.postInvalidateOnAnimation();callback.countDown();}}));
                            action.put("callbackCompleted",callback.await(5,TimeUnit.SECONDS)).put("callbackUptimeMs",callbackAt[0]);actions.put(action);record("visual-invalidate-issued");
                        }
                        if("uia".equals(instruction)){
                            long captureStart=SystemClock.uptimeMillis();Bitmap image=owner.getUiAutomation().takeScreenshot();long captureEnd=SystemClock.uptimeMillis();
                            if(image==null)throw new IllegalStateException("Comparison screenshot unavailable");
                            String name="android-startup-025-comparison-uia.png";
                            try(FileOutputStream out=new FileOutputStream(new File(owner.getTargetContext().getCacheDir(),name))){image.compress(Bitmap.CompressFormat.PNG,100,out);}image.recycle();
                            report.put("uiaComparison",new JSONObject().put("captureStartUptimeMs",captureStart).put("captureEndUptimeMs",captureEnd).put("screenshot",name));
                            record("uia-capture-complete");
                        }
                        if(instruction.matches("record:[a-z0-9-]+"))record(instruction.substring(7));
                        else if(instruction.matches("eval:[a-z0-9-]+")&&!evaluated){evaluated=true;evaluations.put(new JSONObject().put("name",instruction.substring(5)).put("singleReadonlyEvaluation",evalOnce()));record(instruction.substring(5)+"-after-eval");}
                    }
                    Thread.sleep(100);
                }
                report.put("completed",false).put("hostTimeout",true);return;
            }
            Thread.sleep(5000);record("cold-5s-nojs");Thread.sleep(10000);record("cold-15s-nojs");
            JSONArray evaluations=new JSONArray();report.put("evaluations",evaluations);
            for(int cycle=1;cycle<=3;cycle++){
                boolean home=owner.getUiAutomation().performGlobalAction(AccessibilityService.GLOBAL_ACTION_HOME);
                if(!home)throw new IllegalStateException("HOME unavailable");Thread.sleep(500);
                owner.getTargetContext().startActivity(new Intent(owner.getTargetContext(),MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                Thread.sleep(500);record("warm"+cycle+"-500ms-beforejs");Thread.sleep(1500);record("warm"+cycle+"-2s-beforejs");Thread.sleep(4000);record("warm"+cycle+"-6s-beforejs");
                evaluations.put(new JSONObject().put("cycle",cycle).put("singleReadonlyEvaluation",evalOnce()));
                Thread.sleep(500);record("warm"+cycle+"-500ms-afterjs");Thread.sleep(1500);record("warm"+cycle+"-2s-afterjs");
            }
            report.put("completed",true);
        }catch(Throwable error){try{report.put("completed",false).put("errorClass",error.getClass().getSimpleName()).put("error",String.valueOf(error.getMessage()));}catch(Exception ignored){}}
        finally{
            owner.removeMonitor(monitor);
            if(web!=null&&originalLayerCaptured)try{if(!originalLayerRestored)setLayerOnly(originalLayer,"finally-restore");}catch(Exception error){try{report.put("layerRestoreError",error.getClass().getSimpleName());}catch(Exception ignored){}}
            if(contentVisibilityOverride)try{report.put("finallyContentRevert",evalJson("JSON.stringify((()=>{const a=window.__startup025Content||[];a.forEach(x=>{if(x.v)x.e.style.setProperty('content-visibility',x.v,x.p);else x.e.style.removeProperty('content-visibility')});delete window.__startup025Content;return{restored:a.length}})())"));}catch(Exception ignored){}
            if(web!=null&&hostDriven)owner.runOnMainSync(()->{if(staticControl!=null){root.removeView(staticControl);staticControl.destroy();staticControl=null;}if(nativeControl!=null){root.removeView(nativeControl);nativeControl=null;}if(web.getViewTreeObserver().isAlive())web.getViewTreeObserver().removeOnDrawListener(windowDrawListener);if(visibilityHandoffs>0&&web.getVisibility()!=View.VISIBLE)web.setVisibility(View.VISIBLE);});
            try{report.put("messagesSent",0).put("layerChanged",layerChangeCount>0).put("invalidated",explicitInvalidations>0).put("explicitInvalidationCount",explicitInvalidations).put("explicitLayoutRequestCount",explicitLayoutRequests).put("visibilityHandoffCount",visibilityHandoffs).put("detachReattachmentCount",detachReattachments).put("windowTreeDrawCountIsNotWebOnDrawCount",true).put("devtools",false).put("mockFetch",false);flush();}catch(Exception ignored){}
            Bundle result=new Bundle();result.putString("startupResumeReport",report.toString());owner.finish(0,result);
        }
    }
}
