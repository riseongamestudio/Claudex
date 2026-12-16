package com.riseon.cockdex.rust;
import android.app.Activity;
import android.app.PictureInPictureParams;
import android.content.Intent;
import android.net.Uri;
import android.net.ConnectivityManager;
import android.net.Network;
import android.os.Bundle;
import android.webkit.*;
import android.view.View;
import android.util.Base64;
import android.util.Rational;
import android.security.keystore.*;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.util.concurrent.*;
import javax.crypto.*;
import javax.crypto.spec.GCMParameterSpec;
import org.json.JSONObject;

public final class MainActivity extends Activity {
 static { System.loadLibrary("cockdex_phone"); }
 static native String call(String address,String key,String body);
 static native void initRemote(android.content.Context context);
 static native void networkChanged();
 private WebView view;
 private ValueCallback<Uri[]> chooser;
 private ConnectivityManager connectivity;
 private ConnectivityManager.NetworkCallback networkCallback;
 private final ExecutorService queue=Executors.newFixedThreadPool(3);
 private volatile String host="",credential="";
 private static final String ALIAS="cockdex.rust.pair.v1";
 private SecretKey key() throws Exception {
  KeyStore ks=KeyStore.getInstance("AndroidKeyStore");ks.load(null);
  if(ks.containsAlias(ALIAS))return (SecretKey)ks.getKey(ALIAS,null);
  KeyGenerator gen=KeyGenerator.getInstance("AES","AndroidKeyStore");
  gen.init(new KeyGenParameterSpec.Builder(ALIAS,KeyProperties.PURPOSE_ENCRYPT|KeyProperties.PURPOSE_DECRYPT)
   .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
  return gen.generateKey();
 }
 private synchronized void save(String addr,String secret) throws Exception{
  Cipher cipher=Cipher.getInstance("AES/GCM/NoPadding");cipher.init(Cipher.ENCRYPT_MODE,key());
  String iv=Base64.encodeToString(cipher.getIV(),Base64.NO_WRAP);
  String enc=Base64.encodeToString(cipher.doFinal(secret.getBytes(StandardCharsets.UTF_8)),Base64.NO_WRAP);
  if(!getPreferences(0).edit().putString("address",addr).putString("token",iv+"."+enc).commit())throw new Exception();
  credential=secret;host=addr;
 }
 private void restore(){
  try{
   String[] parts=getPreferences(0).getString("token","").split("\\.");
   if(parts.length!=2)return;
   Cipher cipher=Cipher.getInstance("AES/GCM/NoPadding");
   cipher.init(Cipher.DECRYPT_MODE,key(),new GCMParameterSpec(128,Base64.decode(parts[0],Base64.NO_WRAP)));
   credential=new String(cipher.doFinal(Base64.decode(parts[1],Base64.NO_WRAP)),StandardCharsets.UTF_8);
   host=getPreferences(0).getString("address","");
  }catch(Exception ignored){credential="";host="";}
 }
 private void reply(int seq,String response){
  runOnUiThread(()->{if(!isDestroyed()&&view!=null)view.evaluateJavascript("window.receive("+seq+","+JSONObject.quote(response)+")",null);});
 }
 public final class Local {
  @JavascriptInterface public String address(){return host;}
  @JavascriptInterface public String operation(){return java.util.UUID.randomUUID().toString();}
  @JavascriptInterface public String pendingOperations(){return getPreferences(0).getString("pendingOperations","{}");}
  @JavascriptInterface public String draft(String thread){return getPreferences(0).getString("draft."+thread,"");}
  @JavascriptInterface public void saveDraft(String thread,String text){getPreferences(0).edit().putString("draft."+thread,text).commit();}
  @JavascriptInterface public void resolveOperation(String operation,boolean clearDraft){
   synchronized(MainActivity.this){try{
    JSONObject ledger=new JSONObject(pendingOperations());JSONObject row=ledger.optJSONObject(operation);
    if(row==null)return;ledger.remove(operation);
    android.content.SharedPreferences.Editor edit=getPreferences(0).edit().putString("pendingOperations",ledger.toString());
    if(clearDraft)edit.remove("draft."+row.getString("thread"));edit.commit();
   }catch(Exception ignored){}}
  }
  @JavascriptInterface public void compact(){runOnUiThread(()->{try{
   if(android.os.Build.VERSION.SDK_INT>=26)enterPictureInPictureMode(new PictureInPictureParams.Builder().setAspectRatio(new Rational(4,3)).build());
  }catch(Exception ignored){reply(-1,"{\"error\":\"Máy này không hỗ trợ cửa sổ thu nhỏ.\"}");}});}
  @JavascriptInterface public void request(int seq,String body){
   final String selected=host,secret=credential;
   // Commit identity before dispatch. A lost response can only be reconciled by receipt.
   try{JSONObject q=new JSONObject(body);String op=q.optString("operation");
    if(!op.isEmpty()&&java.util.Arrays.asList("send","stop","goal","compact","configure","agent_send","agent_stop").contains(q.optString("action")))synchronized(MainActivity.this){JSONObject ledger=new JSONObject(pendingOperations());
     ledger.put(op,new JSONObject().put("thread",q.getString("thread")).put("action",q.getString("action")).put("text",q.optString("text")));
     if(!getPreferences(0).edit().putString("pendingOperations",ledger.toString()).commit())throw new Exception();
    }
   }catch(Exception ex){reply(seq,"{\"error\":\"Không thể lưu biên nhận trước khi gửi.\",\"notDispatched\":true}");return;}
   queue.execute(()->{
    try{
     JSONObject q=new JSONObject(body);
     if("pair".equals(q.optString("action"))){
      String addr=q.getString("address").trim(),code=q.optString("code").trim();
      if(code.isEmpty())code=secret;
      String result=call(addr,code,"{\"action\":\"list\"}");
      if(new JSONObject(result).has("chats"))save(addr,code);
      reply(seq,result);
     }else if("forget".equals(q.optString("action"))){
      if("auto".equals(selected)&&!secret.isEmpty())try{call("auto",secret,"{\"action\":\"__disconnect_remote\"}");}catch(UnsatisfiedLinkError ignored){}
      getPreferences(0).edit().clear().commit();host="";credential="";reply(seq,"{}");
     }else reply(seq,call(selected,secret,body));
    }catch(Exception ex){reply(seq,"{\"error\":\"Không thể lưu hoặc đọc kết nối.\"}");}
   });
  }
 }
 @Override public void onCreate(Bundle saved){
  super.onCreate(saved);
  try{initRemote(getApplicationContext());}catch(UnsatisfiedLinkError ignored){}
  try{connectivity=(ConnectivityManager)getSystemService(CONNECTIVITY_SERVICE);networkCallback=new ConnectivityManager.NetworkCallback(){
   @Override public void onAvailable(Network network){try{networkChanged();}catch(UnsatisfiedLinkError ignored){}}
   @Override public void onLost(Network network){try{networkChanged();}catch(UnsatisfiedLinkError ignored){}}
  };connectivity.registerDefaultNetworkCallback(networkCallback);}catch(Exception ignored){networkCallback=null;}
  restore();
  view=new WebView(this);
  view.setOnApplyWindowInsetsListener((v,i)->{v.setPadding(i.getSystemWindowInsetLeft(),i.getSystemWindowInsetTop(),i.getSystemWindowInsetRight(),i.getSystemWindowInsetBottom());return i.consumeSystemWindowInsets();});
  WebSettings settings=view.getSettings();
  settings.setJavaScriptEnabled(true);settings.setAllowFileAccess(false);settings.setAllowContentAccess(false);
  // Only user-selected document URIs are granted by ACTION_OPEN_DOCUMENT.
  settings.setAllowContentAccess(true);
  settings.setBlockNetworkLoads(true);settings.setDomStorageEnabled(false);settings.setCacheMode(WebSettings.LOAD_NO_CACHE);
  view.setWebViewClient(new WebViewClient(){
    @Override public boolean shouldOverrideUrlLoading(WebView v,WebResourceRequest r){return true;}
  });
  view.setWebChromeClient(new WebChromeClient(){
   @Override public boolean onShowFileChooser(WebView v,ValueCallback<Uri[]> callback,FileChooserParams params){
    if(chooser!=null)chooser.onReceiveValue(null);chooser=callback;
    Intent intent=new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
    intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE,true);intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
    try{startActivityForResult(intent,41);}catch(Exception e){chooser.onReceiveValue(null);chooser=null;}
    return true;
   }
  });
  view.addJavascriptInterface(new Local(),"Cockdex");
  setContentView(view);
  try(java.io.InputStream in=getAssets().open("index.html")){
   java.io.ByteArrayOutputStream out=new java.io.ByteArrayOutputStream();
   byte[] buf=new byte[8192];int n;
   while((n=in.read(buf))>0)out.write(buf,0,n);
   view.loadDataWithBaseURL("https://cockdex.invalid/",out.toString("UTF-8"),"text/html","UTF-8",null);
  }catch(Exception e){finish();}
 }
 @Override protected void onActivityResult(int request,int result,Intent data){
  super.onActivityResult(request,result,data);
  if(request==41&&chooser!=null){Uri[] uris=null;
   if(result==RESULT_OK&&data!=null){if(data.getClipData()!=null){int n=data.getClipData().getItemCount();uris=new Uri[n];for(int i=0;i<n;i++)uris[i]=data.getClipData().getItemAt(i).getUri();}else if(data.getData()!=null)uris=new Uri[]{data.getData()};}
   chooser.onReceiveValue(uris);chooser=null;
  }
 }
 @Override public void onPictureInPictureModeChanged(boolean compact,android.content.res.Configuration configuration){super.onPictureInPictureModeChanged(compact,configuration);if(view!=null)view.evaluateJavascript("document.body.classList.toggle('compact',"+compact+")",null);}
 @Override public void onBackPressed(){view.evaluateJavascript("window.goBack&&window.goBack()",res->{if(!"true".equals(res))finish();});}
 @Override protected void onDestroy(){if(connectivity!=null&&networkCallback!=null)try{connectivity.unregisterNetworkCallback(networkCallback);}catch(Exception ignored){}if(chooser!=null){chooser.onReceiveValue(null);chooser=null;}queue.shutdownNow();view.removeJavascriptInterface("Cockdex");view.destroy();view=null;super.onDestroy();}
}
