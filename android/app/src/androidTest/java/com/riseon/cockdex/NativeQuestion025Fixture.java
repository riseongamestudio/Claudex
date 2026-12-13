package com.riseon.cockdex;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.net.Uri;
import android.graphics.Bitmap;
import android.os.Bundle;
import android.webkit.WebView;
import java.io.File;
import java.io.FileOutputStream;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import org.json.JSONObject;

/** Host taps one actual original async question; never creates or answers it in JS. */
final class NativeQuestion025Fixture {
    private final Instrumentation owner;
    private WebView web;
    private final JSONObject report=new JSONObject();
    private static final String MARKER="COCKDEX_QA_LOSSLESS025";
    private static final String ANSWER="COCKDEX_QA_025_SELECT";
    NativeQuestion025Fixture(Instrumentation value){owner=value;}
    private JSONObject eval(String expression)throws Exception{
        CountDownLatch done=new CountDownLatch(1);String[] value={"null"};
        owner.runOnMainSync(()->web.evaluateJavascript(expression,result->{value[0]=result;done.countDown();}));
        if(!done.await(5,TimeUnit.SECONDS))throw new IllegalStateException("Owned evaluation timeout");
        return new JSONObject(value[0]);
    }
    private void save()throws Exception{
        Files.write(new File(owner.getTargetContext().getCacheDir(),"cockdex-question025-report.json").toPath(),report.toString().getBytes(StandardCharsets.UTF_8));
    }
    private void screenshot(String stage)throws Exception{
        Bitmap bitmap=owner.getUiAutomation().takeScreenshot();if(bitmap==null)return;
        String name="cockdex-question025-"+stage+".png";
        try(FileOutputStream stream=new FileOutputStream(new File(owner.getTargetContext().getCacheDir(),name))){bitmap.compress(Bitmap.CompressFormat.PNG,100,stream);}bitmap.recycle();report.put(stage+"_screenshot",name);
    }
    private JSONObject state()throws Exception{
        return eval("(()=>{const matches=[...document.querySelectorAll('.control-request')].filter(n=>n.textContent.includes("+JSONObject.quote(MARKER)+"));const f=matches.length===1?matches[0]:null;const point=n=>{const r=n?.getBoundingClientRect();return r?{x:r.x+r.width/2,y:r.y+r.height/2}:null};const opts=f?[...f.querySelectorAll('input[type=radio]')].map(n=>({name:n.name,value:n.value,checked:n.checked,point:point(n),description:n.closest('label')?.querySelector('small')?.textContent||''})):[];const wanted=opts.filter(n=>n.value.startsWith("+JSONObject.quote(ANSWER)+"));const b=f?[...f.querySelectorAll('button')].find(n=>n.textContent==='Gửi câu trả lời'):null;return{matches:matches.length,key:f?.dataset.request||null,selected:wanted.length>0&&wanted.every(n=>n.checked),options:opts,legends:f?[...f.querySelectorAll('legend')].map(n=>n.textContent):[],send:point(b),busy:!!b?.disabled,status:f?.querySelector('.control-request-status')?.textContent||'',posts:window.__questionQa?.posts||[],dispatches:window.__questionQa?.dispatches||[],dpr:devicePixelRatio,hash:location.hash,viewport:{w:innerWidth,h:innerHeight},diagnostic:{ready:document.readyState,bodyLength:document.body?.textContent.length||0,nodeCount:document.querySelectorAll('*').length,requestKeys:[...document.querySelectorAll('.control-request')].map(n=>n.dataset.request),bodySuffix:document.body?.textContent.slice(-180)||''}}})()");
    }
    void run(){
        Instrumentation.ActivityMonitor monitor=owner.addMonitor(MainActivity.class.getName(),null,false);
        try{
            owner.getTargetContext().startActivity(new Intent(owner.getTargetContext(),MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            Activity activity=monitor.waitForActivityWithTimeout(15000);
            if(activity==null)throw new IllegalStateException("Owned Activity unavailable");
            owner.runOnMainSync(()->{try{Field f=MainActivity.class.getDeclaredField("web");f.setAccessible(true);web=(WebView)f.get(activity);}catch(Exception error){throw new RuntimeException(error);}});
            String paired=owner.getTargetContext().getSharedPreferences("cockpit",0).getString("paired_server_id","");
            activity.startActivity(new Intent(activity,MainActivity.class).setAction("com.riseon.cockdex.OPEN_REQUEST").setData(Uri.parse("cockdex://request/"+paired+"/01a25481-72e8-7611-b936-d44aebb42d0e/task-complete-questionqa")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            JSONObject initial=null;
            for(int n=0;n<400;n++){Thread.sleep(150);try{initial=state();if(n%25==0){report.put("loading_last",initial);save();}if(initial.optInt("matches")==1)break;}catch(Exception navigation){if(n>30)throw navigation;}}
            if(initial==null||initial.optInt("matches")!=1){report.put("initial_last",initial);throw new IllegalStateException("Exact original question unavailable");}
            eval("(()=>{const f=[...document.querySelectorAll('.control-request')].find(n=>n.textContent.includes("+JSONObject.quote(MARKER)+"));f.scrollIntoView({block:'center'});const key=f.dataset.request;window.__questionQa={key,fetch:window.fetch,posts:[],dispatches:[]};const q=window.__questionQa;window.fetch=async function(...args){try{const body=JSON.parse(args[1]?.body||'{}');if(body.action==='respond'&&body.request_key===key){q.dispatches.push({request_key:body.request_key,response:body.response,all_buttons_disabled:[...f.querySelectorAll('button')].every(b=>b.disabled),status:f.querySelector('.control-request-status')?.textContent||'',at:performance.now()});}}catch(e){}const r=await q.fetch.apply(this,args);try{const b=JSON.parse(args[1]?.body||'{}');if(b.action==='respond'&&b.request_key===key){const d=await r.clone().json();q.posts.push({status:r.status,submitted:d.submitted===true,response:b.response});}}catch(e){}return r;};return{ready:true};})()");
            Thread.sleep(500);report.put("initial_ready",state());report.put("ready",report.getJSONObject("initial_ready"));screenshot("ready");save();
            for(int n=0;n<1800;n++){Thread.sleep(120);JSONObject s=state();if(s.optBoolean("selected")){report.put("selected",s);screenshot("selected");save();break;}report.put("ready",s);save();}
            for(int n=0;n<450;n++){Thread.sleep(120);JSONObject s=state();if(s.optBoolean("selected")){report.put("selected",s);save();}if(s.optBoolean("busy")&&!report.has("busy")){report.put("busy",s);screenshot("busy");save();}if(s.optJSONArray("posts").length()>0&&s.optInt("matches")==0){report.put("settled",s);screenshot("settled");save();break;}}
            report.put("completed",report.has("settled")).put("physical_host_taps",true).put("devtools_attached",false);
        }catch(Throwable error){try{report.put("completed",false).put("error_class",error.getClass().getSimpleName()).put("error_message",error.getMessage());}catch(Exception ignored){}}
        finally{
            if(web!=null)try{eval("(()=>{if(window.__questionQa){window.fetch=window.__questionQa.fetch;delete window.__questionQa;}return{restored:true}})()");}catch(Exception ignored){}
            owner.removeMonitor(monitor);try{save();}catch(Exception ignored){}Bundle result=new Bundle();result.putString("native_question_report",report.toString());owner.finish(0,result);
        }
    }
}
