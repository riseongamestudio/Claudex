package com.riseon.cockdex.rust;

import android.content.*;
import android.net.Uri;
import android.os.Bundle;
import android.util.Base64;
import android.view.KeyEvent;
import android.view.inputmethod.*;
import android.webkit.WebView;
import java.io.InputStream;
import java.util.concurrent.*;
import org.json.JSONObject;

/** IME rich-content paste. Only an explicit paste or keyboard commit reads content. */
final class ChatWebView extends WebView {
 private volatile String editor="";
 private final ExecutorService reads=Executors.newSingleThreadExecutor();
 ChatWebView(Context context){super(context);}
 void editor(String id){editor=id==null?"":id;}
 @Override public InputConnection onCreateInputConnection(EditorInfo out){
  InputConnection base=super.onCreateInputConnection(out);
  if(base==null)return null;
  if((out.inputType&android.text.InputType.TYPE_TEXT_FLAG_MULTI_LINE)!=0)
   out.contentMimeTypes=new String[]{"image/png","image/jpeg","image/webp","image/gif"};
  return new InputConnectionWrapper(base,false){
   @Override public boolean commitContent(InputContentInfo info,int flags,Bundle options){
    String destination=editor;
    if(info==null||destination.isEmpty()||!info.getDescription().hasMimeType("image/*"))
     return super.commitContent(info,flags,options);
    boolean grant=(flags&InputConnection.INPUT_CONTENT_GRANT_READ_URI_PERMISSION)!=0;
    try{
     if(grant)info.requestPermission();
     enqueue(info.getContentUri(),destination,grant?info:null);
     return true;
    }catch(Exception e){if(grant)release(info);return false;}
   }
   @Override public boolean performContextMenuAction(int id){
    return (id==android.R.id.paste&&pasteImages())||super.performContextMenuAction(id);
   }
  };
 }
 @Override public boolean onKeyShortcut(int key,KeyEvent event){
  return (key==KeyEvent.KEYCODE_V&&event.hasModifiers(KeyEvent.META_CTRL_ON)&&pasteImages())||super.onKeyShortcut(key,event);
 }
 private boolean pasteImages(){
  String destination=editor;
  if(destination.isEmpty())return false;
  try{
   ClipboardManager cm=getContext().getSystemService(ClipboardManager.class);
   ClipDescription desc=cm.getPrimaryClipDescription();
   if(desc==null||!desc.hasMimeType("image/*"))return false;
   ClipData clip=cm.getPrimaryClip();
   if(clip==null)return false;
   boolean handled=false;
   for(int i=0;i<clip.getItemCount();i++){
    Uri uri=clip.getItemAt(i).getUri();
    if(uri!=null&&"content".equals(uri.getScheme())){enqueue(uri,destination,null);handled=true;}
   }
   return handled;
  }catch(Exception e){return false;}
 }
 private static void release(InputContentInfo info){try{info.releasePermission();}catch(Exception ignored){}}
 private void enqueue(Uri uri,String destination,InputContentInfo permission){
  reads.execute(()->{
   String token=java.util.UUID.randomUUID().toString();
   try{
    if(!destination.equals(editor))return;
    ContentResolver resolver=getContext().getContentResolver();
    if(!"content".equals(uri.getScheme())||uri.getAuthority()==null||
       uri.getAuthority().startsWith(getContext().getPackageName()+"."))throw new SecurityException();
    String mime=resolver.getType(uri);
    if(mime==null||!mime.matches("image/(png|jpeg|webp|gif)"))throw new IllegalArgumentException();
    if(!emit(destination,token,"start",mime))return;
    try(InputStream stream=resolver.openInputStream(uri)){
     byte[] buf=new byte[192*1024];int n,total=0;
     while((n=stream.read(buf))!=-1){
      if(n==0)continue;
      total+=n;
      if(total>32*1024*1024)throw new IllegalArgumentException();
      if(!emit(destination,token,"data",Base64.encodeToString(buf,0,n,Base64.NO_WRAP)))return;
     }
     if(total==0)throw new IllegalArgumentException();
    }
    emit(destination,token,"end","");
   }catch(Exception e){try{emit(destination,token,"error","");}catch(Exception ignored){}}
   finally{if(permission!=null)release(permission);}
  });
 }
 // Wait on the I/O thread for each chunk so WebView never queues an entire image.
 private boolean emit(String destination,String token,String kind,String data)throws Exception{
  CompletableFuture<Boolean> ack=new CompletableFuture<>();
  post(()->{
   if(!destination.equals(editor)){ack.complete(false);return;}
   evaluateJavascript("window.imeImage("+JSONObject.quote(destination)+","+JSONObject.quote(token)+","+
     JSONObject.quote(kind)+","+JSONObject.quote(data)+")",v->ack.complete("true".equals(v)));
  });
  return ack.get(10,TimeUnit.SECONDS);
 }
 @Override public void destroy(){editor="";reads.shutdown();super.destroy();}
}
