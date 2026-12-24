package com.riseon.cockdex.rust;
import android.app.Activity;
import android.app.PictureInPictureParams;
import android.content.Intent;
import android.net.Uri;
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

public final class MainActivity extends Activity implements AppUpdate.Observer {
 static { System.loadLibrary("claudex_phone"); }
 static native String renderMarkdown(String text);
 static native String call(String address,String key,String body);
 static native void initRemote(android.content.Context context);
 static native void networkChanged();
 private Gallery gallery;
 private volatile ChatWebView view;
 private ValueCallback<Uri[]> chooser;
 private String pendingQrPayload="";
 private MobileNotifications notifications;
 private AppUpdate updates;
 private final Runnable updateTick=new Runnable(){
  @Override public void run(){
   if(resumed&&view!=null&&updates!=null&&!isDestroyed())view.postDelayed(this,updates.nextCheckDelay());
  }
 };
 private android.app.AlertDialog updateDialog;
 private final ExecutorService queue=Executors.newFixedThreadPool(3);
 private volatile String host="",credential="",scope="";
 private int pairingRequest;
 private static String scopeFor(String secret)throws Exception{
  byte[] digest=java.security.MessageDigest.getInstance("SHA-256").digest(secret.getBytes(StandardCharsets.UTF_8));
  return "peer."+Base64.encodeToString(digest,Base64.NO_WRAP|Base64.URL_SAFE)+".";
 }
 private static final String ALIAS="cockdex.rust.pair.v1";
 private static SecretKey key() throws Exception {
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
  if(!getPreferences(0).edit().putString("address",addr).putString("token",iv+"."+enc).putBoolean("peerScoped",true).commit())throw new Exception();
  scope=scopeFor(secret);credential=secret;host=addr;
  if(notifications!=null){notifications.connectionChanged();runOnUiThread(()->{if(resumed)BackgroundNotifications.reconcile(this);});}
 }
 // Pre-0.2.4 Rust builds stored the open peer's drafts and delivery locks
 // without a prefix. Bind them only after decrypting that saved pairing,
 // never on save() of a newly scanned key.
 private void bindSavedPeer(String prefix)throws Exception{
  android.content.SharedPreferences prefs=getPreferences(0);
  if(prefs.getBoolean("peerScoped",false))return;
  android.content.SharedPreferences.Editor edit=prefs.edit();
  for(java.util.Map.Entry<String,?> entry:prefs.getAll().entrySet()){
   String k=entry.getKey();
   if(!(k.equals("pendingOperations")||k.startsWith("draft.")))continue;
   if(!(entry.getValue() instanceof String))continue;
   String value=(String)entry.getValue();
   if(!prefs.contains(prefix+k))edit.putString(prefix+k,value);
   else if(k.equals("pendingOperations")){
    // 0.2.4 may already have recorded newer operations, even an empty
    // ledger after a successful send. Preserve every unresolved UUID.
    JSONObject current=new JSONObject(prefs.getString(prefix+k,"{}"));
    JSONObject older=new JSONObject(value);
    for(java.util.Iterator<String> ids=older.keys();ids.hasNext();){
     String id=ids.next();
     if(!current.has(id))current.put(id,older.get(id));
    }
    edit.putString(prefix+k,current.toString());
   }
   edit.remove(k);
  }
  if(!edit.putBoolean("peerScoped",true).commit())throw new Exception();
 }
 private void restore(){
  try{
   String[] parts=getPreferences(0).getString("token","").split("\\.");
   if(parts.length!=2)return;
   Cipher cipher=Cipher.getInstance("AES/GCM/NoPadding");
   cipher.init(Cipher.DECRYPT_MODE,key(),new GCMParameterSpec(128,Base64.decode(parts[0],Base64.NO_WRAP)));
   credential=new String(cipher.doFinal(Base64.decode(parts[1],Base64.NO_WRAP)),StandardCharsets.UTF_8);
   scope=scopeFor(credential);
   bindSavedPeer(scope);
   host=getPreferences(0).getString("address","");
  }catch(Exception ignored){credential="";host="";}
 }
 // Activity.getPreferences uses this exact local class name, also in the release package.
 // Share the existing encrypted pairing store with the service; no second token or migration.
 private static android.content.SharedPreferences savedPreferences(android.content.Context context){
  String name=MainActivity.class.getName(),prefix=context.getPackageName()+".";
  if(name.startsWith(prefix))name=name.substring(prefix.length());
  return context.getSharedPreferences(name,0);
 }
 static boolean hasSavedConnection(android.content.Context context){android.content.SharedPreferences prefs=savedPreferences(context);return !prefs.getString("address","").isEmpty()&&!prefs.getString("token","").isEmpty();}
 static String route(android.content.Context context,String address){
  // A saved pairing is a PeerLink identity, not a permanent LAN address.
  // Always let the transport select direct/relay after Wi-Fi, 4G, or PC
  // network changes. The address remains only as legacy bootstrap metadata.
  if(!address.isEmpty())return "auto";
  return address;
 }
 private static volatile String lastRoute="";
 static String connectedCall(android.content.Context context,String address,String token,String body) {
  initRemote(context.getApplicationContext());
  String selected=route(context,address);
  String result=call(selected,token,body);
  // Auto-discovery is preferred after pairing, but a saved LAN/bootstrap
  // endpoint remains a safe read-only fallback when discovery is unavailable
  // (for example an ADB-reverse fixture or a fresh Wi-Fi route). Never retry
  // writes here: an ambiguous send must remain single-dispatch.
  if(!selected.equals(address)&&resultHasError(result)&&readOnlyBody(body))result=call(address,token,body);
  try {
   JSONObject data=new JSONObject(result);
   org.json.JSONArray path=data.optJSONArray("_transport");
   if(path!=null && !lastRoute.equals(path.toString())){
    lastRoute=path.toString();android.util.Log.i("ClaudexRoute","Authenticated response "+lastRoute);
   }
   if(data.has("refresh_in_ms")&&!data.has("error"))StatsWidget.publish(context,data);
  } catch(org.json.JSONException ignored){}
  return result;
 }
 static boolean resultHasError(String result){try{return new JSONObject(result).has("error");}catch(Exception ignored){return true;}}
 static boolean readOnlyBody(String body){
  try{String action=new JSONObject(body).optString("action");return java.util.Arrays.asList("list","metrics","overview","accounts","notices","recovery_log","history","photo","detail","video","agents","timers","requests","goal_info","questions","models","receipt","upload_status","state").contains(action);}
  catch(Exception ignored){return false;}
 }
 static String savedCall(android.content.Context context,String body){
  try{android.content.SharedPreferences prefs=savedPreferences(context);String address=prefs.getString("address","");String[] parts=prefs.getString("token","").split("\\.");if(address.isEmpty()||parts.length!=2)return "{\"error\":\"Chưa ghép nối\"}";
   Cipher cipher=Cipher.getInstance("AES/GCM/NoPadding");cipher.init(Cipher.DECRYPT_MODE,key(),new GCMParameterSpec(128,Base64.decode(parts[0],Base64.NO_WRAP)));
   String token=new String(cipher.doFinal(Base64.decode(parts[1],Base64.NO_WRAP)),StandardCharsets.UTF_8);return connectedCall(context,address,token,body);
  }catch(Exception|UnsatisfiedLinkError failure){return "{\"error\":\"Không đọc được kết nối thông báo\"}";}
 }
 private void reply(int seq,String response){
  runOnUiThread(()->{if(!isDestroyed()&&view!=null)view.evaluateJavascript("window.receive("+seq+","+JSONObject.quote(response)+")",null);});
 }
 public final class Local {
  @JavascriptInterface public void editorFocus(String token){ChatWebView current=view;if(current!=null)current.editor(token);}
  @JavascriptInterface public void checkUpdate(){
   if(updates!=null)updates.check();
  }
  @JavascriptInterface public void downloadUpdate(){
   runOnUiThread(()->confirmUpdate());
  }
  @JavascriptInterface public void galleryRequest(String action,String json){runOnUiThread(()->{if(gallery!=null)gallery.request(action,json);});}
  @JavascriptInterface public String markdown(String text){return renderMarkdown(text);}
  @JavascriptInterface public String address(){return host;}
  @JavascriptInterface public String operation(){return java.util.UUID.randomUUID().toString();}
  @JavascriptInterface public void scanPairing(){runOnUiThread(()->{if(isFinishing()||isDestroyed())return;try{startActivityForResult(new Intent(MainActivity.this,QrScannerActivity.class),42);}catch(Exception ignored){reply(-1,"{\"error\":\"Chưa mở được máy quét QR. Bạn vẫn có thể nhập mã.\"}");}});}
  @JavascriptInterface public String notificationSettings(){return notifications.settings();}
  @JavascriptInterface public String configureNotifications(String json){String result=notifications.configure(json);runOnUiThread(()->{if(resumed)BackgroundNotifications.reconcile(MainActivity.this);});return result;}
  @JavascriptInterface public void requestNotificationPermission(){runOnUiThread(()->{if(android.os.Build.VERSION.SDK_INT>=33&&!isDestroyed())requestPermissions(new String[]{android.Manifest.permission.POST_NOTIFICATIONS},72);});}
  @JavascriptInterface public void openNotificationSettings(){runOnUiThread(()->{Intent intent=new Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(android.provider.Settings.EXTRA_APP_PACKAGE,getPackageName());try{startActivity(intent);}catch(Exception ignored){}});}
  @JavascriptInterface public String notificationTarget(){return getIntent().getStringExtra("noticeThread")==null?"":getIntent().getStringExtra("noticeThread");}
  @JavascriptInterface public String pendingOperations(){return getPreferences(0).getString(scope+"pendingOperations","{}");}
  @JavascriptInterface public String draftScope(){return scope;}
  @JavascriptInterface public String draft(String thread){return getPreferences(0).getString(scope+"draft."+thread,"");}
  @JavascriptInterface public void saveDraft(String thread,String text){getPreferences(0).edit().putString(scope+"draft."+thread,text).apply();}
  @JavascriptInterface public void resolveOperation(String operation,boolean clearDraft){
   synchronized(MainActivity.this){try{
    JSONObject ledger=new JSONObject(pendingOperations());JSONObject row=ledger.optJSONObject(operation);
    if(row==null)return;ledger.remove(operation);
    android.content.SharedPreferences.Editor edit=getPreferences(0).edit().putString(scope+"pendingOperations",ledger.toString());
    if(clearDraft)edit.remove(scope+"draft."+row.getString("thread"));edit.commit();
   }catch(Exception ignored){}}
  }
  @JavascriptInterface public void compact(){runOnUiThread(()->{try{
   if(android.os.Build.VERSION.SDK_INT>=26)enterPictureInPictureMode(new PictureInPictureParams.Builder().setAspectRatio(new Rational(4,3)).build());
  }catch(Exception ignored){reply(-1,"{\"error\":\"Máy này không hỗ trợ cửa sổ thu nhỏ.\"}");}});}
  @JavascriptInterface public boolean expirePair(int seq){
   synchronized(MainActivity.this){
    if(pairingRequest!=seq)return false;
    pairingRequest=0;return true;
   }
  }
  @JavascriptInterface public void request(int seq,String body){
   final String selected,secret;
   synchronized(MainActivity.this){
    selected=host;secret=credential;
   // Commit identity before dispatch. A lost response can only be reconciled by receipt.
   try{JSONObject q=new JSONObject(body);String op=q.optString("operation");
    if("pair".equals(q.optString("action"))||"forget".equals(q.optString("action")))pairingRequest=seq;
    if(!op.isEmpty()&&java.util.Arrays.asList("send","stop","resume","goal","goal_update","goal_clear","compact","configure","agent_send","agent_stop").contains(q.optString("action")))synchronized(MainActivity.this){JSONObject ledger=new JSONObject(pendingOperations());
     ledger.put(op,new JSONObject().put("thread",q.getString("thread")).put("action",q.getString("action")).put("text",q.optString("text")));
     if(!getPreferences(0).edit().putString(scope+"pendingOperations",ledger.toString()).commit())throw new Exception();
    }
   }catch(Exception ex){reply(seq,"{\"error\":\"Không thể lưu biên nhận trước khi gửi.\",\"notDispatched\":true}");return;}
   }
   queue.execute(()->{
    try{
     JSONObject q=new JSONObject(body);
     if("pair".equals(q.optString("action"))){
      String addr=q.getString("address").trim(),code=q.optString("code").trim();
      if(code.isEmpty())code=secret;
      // The first pairing probe must use the endpoint the user entered. The
      // saved pairing may use PeerLink auto-discovery afterwards, but forcing
      // `auto` before the identity is saved makes loopback/QR bootstrap
      // endpoints unreachable (and leaves the setup screen showing a generic
      // connection error).
      String result=call(addr,code,"{\"action\":\"list\"}");
      JSONObject response=new JSONObject(result);
      synchronized(MainActivity.this){
       if(pairingRequest!=seq||isDestroyed()||isFinishing())return;
       if(response.optJSONArray("chats")!=null&&!response.has("error")){
        save(addr,code);response.put("peerChanged",!secret.equals(code));
       }else if(!response.has("error"))response.put("error","Chưa xác nhận được máy tính.");
       reply(seq,response.toString());pairingRequest=0;
      }
     }else if("forget".equals(q.optString("action"))){
      synchronized(MainActivity.this){
       if(pairingRequest!=seq||isDestroyed()||isFinishing())return;
       android.content.SharedPreferences prefs=getPreferences(0);
       android.content.SharedPreferences.Editor edit=prefs.edit().remove("address").remove("token");
       for(String k:prefs.getAll().keySet())if((!scope.isEmpty()&&k.startsWith(scope))||k.startsWith("draft.")||k.equals("pendingOperations"))edit.remove(k);
       if(!edit.commit())throw new Exception();
       host="";credential="";scope="";notifications.connectionChanged();BackgroundNotifications.stop(MainActivity.this);reply(seq,"{}");pairingRequest=0;
      }
      if(!secret.isEmpty())try{call("auto",secret,"{\"action\":\"__disconnect_remote\"}");}catch(UnsatisfiedLinkError ignored){}
     }else reply(seq,connectedCall(MainActivity.this,selected,secret,body));
    }catch(Exception ex){reply(seq,"{\"error\":\"Không thể lưu hoặc đọc kết nối.\"}");}
   });
  }
 }
 @Override public void onCreate(Bundle saved){
  super.onCreate(saved);
  try{initRemote(getApplicationContext());}catch(UnsatisfiedLinkError ignored){}
  NetworkChanges.start(this,this);
  restore();
  notifications=MobileNotifications.get(this);
  updates=AppUpdate.get(this);
  view=new ChatWebView(this);
  // Keep the WebView root exposed to Android accessibility from the first
  // frame.  UiAutomation can otherwise see an empty hierarchy during a cold
  // launch even though the page is already being restored.
  view.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
  view.setFocusable(true);
  gallery=new Gallery(this,new Gallery.Callback(){
    public void emit(String json){if(view!=null)view.evaluateJavascript("window.ClaudexGallery&&window.ClaudexGallery.receive("+json+")",null);}
    public void files(Uri[] uris){ValueCallback<Uri[]> cb=chooser;chooser=null;if(cb!=null)cb.onReceiveValue(uris);}
  });
  view.setOnApplyWindowInsetsListener((v,i)->{v.setPadding(i.getSystemWindowInsetLeft(),i.getSystemWindowInsetTop(),i.getSystemWindowInsetRight(),i.getSystemWindowInsetBottom());return i.consumeSystemWindowInsets();});
  WebSettings settings=view.getSettings();
  settings.setJavaScriptEnabled(true);settings.setAllowFileAccess(false);settings.setAllowContentAccess(false);
  // Only user-selected document URIs are granted by ACTION_OPEN_DOCUMENT.
  settings.setAllowContentAccess(true);
  // Persist local presentation choices under the fixed claudex.invalid asset origin.
  settings.setBlockNetworkLoads(true);settings.setDomStorageEnabled(true);settings.setCacheMode(WebSettings.LOAD_NO_CACHE);
  view.setWebViewClient(new WebViewClient(){
    @Override public boolean shouldOverrideUrlLoading(WebView v,WebResourceRequest r){return true;}
    @Override public void onPageFinished(WebView v,String url){gallery.install(v);openNoticeTarget();deliverQrPayload();if(updates!=null)updates.attach(MainActivity.this);}
  });
  view.setWebChromeClient(new WebChromeClient(){
   @Override public boolean onShowFileChooser(WebView v,ValueCallback<Uri[]> callback,FileChooserParams params){
    if(chooser!=null)chooser.onReceiveValue(null);chooser=callback;
    for(String type:params.getAcceptTypes())if("image/*".equals(type)){gallery.open();return true;}
    Intent intent=new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
    intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE,true);intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
    try{startActivityForResult(intent,41);}catch(Exception e){chooser.onReceiveValue(null);chooser=null;}
    return true;
   }
  });
  view.addJavascriptInterface(new Local(),"Claudex");
  setContentView(view);
  if(android.os.Build.VERSION.SDK_INT>=33)registerSystemBack();
  try(java.io.InputStream in=getAssets().open("index.html")){
   java.io.ByteArrayOutputStream out=new java.io.ByteArrayOutputStream();
   byte[] buf=new byte[8192];int n;
   while((n=in.read(buf))>0)out.write(buf,0,n);
   String html=out.toString("UTF-8");
   // Trusted APK code only: the synthetic HTTPS origin cannot resolve a relative asset URL.
   for(String asset:new String[]{"quotes.js","pairing-qr.js"})try(java.io.InputStream qr=getAssets().open(asset)){
    java.io.ByteArrayOutputStream script=new java.io.ByteArrayOutputStream();while((n=qr.read(buf))>0)script.write(buf,0,n);
    String inline="<script>"+script.toString("UTF-8").replace("</script","<\\/script")+"</script>";
    String tag="<script src=\""+asset+"\"></script>";
    html=html.contains(tag)?html.replace(tag,inline):html+inline;
   }
   view.loadDataWithBaseURL("https://claudex.invalid/",html,"text/html","UTF-8",null);
  }catch(Exception e){finish();}
 }
 private void openNoticeTarget(){String thread=getIntent().getStringExtra("noticeThread");if(thread!=null&&view!=null)view.evaluateJavascript("window.openNoticeThread&&window.openNoticeThread("+JSONObject.quote(thread)+")",null);}
 @Override public void updateChanged(String message,boolean actionable,String state){
  if(view==null||isDestroyed()||message.isEmpty())return;
  if(resumed&&updates!=null){
   long delay=updates.retryDelay();
   if(delay>0){view.removeCallbacks(updateTick);view.postDelayed(updateTick,delay);}
  }
  // Keep the existing two-argument UI contract; newer UI can optionally show progress/state.
  view.evaluateJavascript("window.updateResult&&window.updateResult("+JSONObject.quote(message)+","+actionable+");window.updateDownloadState&&window.updateDownloadState("+JSONObject.quote(state)+")",null);
 }
 @Override public void updateReady(){if(resumed)confirmUpdate();}
 private void confirmUpdate(){
  if(updates==null||updates.isBusy()||updates.version().isEmpty()||isFinishing()||isDestroyed()||!resumed||(updateDialog!=null&&updateDialog.isShowing()))return;
  final boolean install=updates.isReady();
  updateDialog=new android.app.AlertDialog.Builder(this).setTitle(install?"Cài Claudex "+updates.version()+"?":"Tải Claudex "+updates.version()+"?")
   .setMessage(install?"Gói sẽ được kiểm tra lại trước khi mở trình cài đặt Android. Bạn quyết định cài đặt trong màn hình hệ thống.":"Tải APK từ bản phát hành GitHub chính thức. Claudex sẽ kiểm tra SHA-256, dung lượng, tên gói, phiên bản và chữ ký trước khi cho phép cài.")
   .setNegativeButton("Để sau",null).setPositiveButton(install?"Tiếp tục cài đặt":"Tải bản cập nhật",(dialog,which)->{if(install)updates.install(this);else updates.download();}).create();
  updateDialog.setOnDismissListener(dialog->{updateDialog=null;if(updates!=null&&!isDestroyed())updates.attach(this);});updateDialog.show();
 }
 private void deliverQrPayload(){if(view==null||pendingQrPayload.isEmpty())return;final String payload=pendingQrPayload;view.evaluateJavascript("window.ClaudexQr?(window.ClaudexQr.scanned("+JSONObject.quote(payload)+"),true):false",result->{if("true".equals(result)&&pendingQrPayload.equals(payload))pendingQrPayload="";});}
 @Override protected void onNewIntent(Intent intent){super.onNewIntent(intent);setIntent(intent);openNoticeTarget();}
 private boolean resumed;
 void routeChanged(){
  if(resumed&&view!=null&&!isFinishing()&&!isDestroyed())
   view.evaluateJavascript("window.routeChanged?.()",null);
 }
 @Override protected void onResume(){super.onResume();resumed=true;if(updates!=null)updates.attach(this);
  sendBroadcast(new Intent(this,StatsWidget.class).setAction("com.riseon.cockdex.rust.UPDATE_STATS"));
  if(view!=null&&"com.riseon.cockdex".equals(getPackageName())){
   view.removeCallbacks(updateTick);view.postDelayed(updateTick,15000);
  }
  NetworkChanges.refresh();if(notifications!=null)notifications.start(this);BackgroundNotifications.reconcile(this);refreshNotificationSettings();}
 @Override protected void onPause(){resumed=false;if(view!=null)view.removeCallbacks(updateTick);if(notifications!=null&&!isInPictureInPictureMode())notifications.stop(this);super.onPause();}
 private void refreshNotificationSettings(){if(view!=null)view.evaluateJavascript("window.refreshPhoneNotificationSettings&&window.refreshPhoneNotificationSettings()",null);}
 @Override protected void onActivityResult(int request,int result,Intent data){
  super.onActivityResult(request,result,data);
  if(updates!=null&&updates.activityResult(request,result))return;
  if(gallery!=null&&gallery.activityResult(request,result,data))return;
  if(request==42&&result==RESULT_OK&&data!=null){String payload=data.getStringExtra(QrScannerActivity.EXTRA_PAYLOAD);if(payload!=null&&payload.length()<=4096){pendingQrPayload=payload;deliverQrPayload();}return;}
  if(request==41&&chooser!=null){Uri[] uris=null;
   if(result==RESULT_OK&&data!=null){if(data.getClipData()!=null){int n=data.getClipData().getItemCount();uris=new Uri[n];for(int i=0;i<n;i++)uris[i]=data.getClipData().getItemAt(i).getUri();}else if(data.getData()!=null)uris=new Uri[]{data.getData()};}
   chooser.onReceiveValue(uris);chooser=null;
  }
 }
 @Override public void onPictureInPictureModeChanged(boolean compact,android.content.res.Configuration configuration){super.onPictureInPictureModeChanged(compact,configuration);if(notifications!=null){if(compact||hasWindowFocus())notifications.start(this);else notifications.stop(this);}if(view!=null)view.evaluateJavascript("document.body.classList.toggle('compact',"+compact+")",null);}
 @Override public void onRequestPermissionsResult(int code,String[] permissions,int[] grants){
  super.onRequestPermissionsResult(code,permissions,grants);
  if(gallery!=null)gallery.permissionResult(code,permissions,grants);
  if(code==72&&resumed){BackgroundNotifications.reconcile(this);refreshNotificationSettings();}
 }
 // A missing JS result during WebView restore is not an instruction to exit.
 private boolean backPending;
 private void navigateBack(){
  if(view==null||backPending||isFinishing()||isDestroyed())return;
  backPending=true;
  view.evaluateJavascript("typeof window.goBack==='function' ? window.goBack() : null",result->{
   backPending=false;
   if("false".equals(result)&&!isFinishing()&&!isDestroyed())finish();
  });
 }
 @Override public void onBackPressed(){navigateBack();}
 @android.annotation.TargetApi(33)
 private void registerSystemBack(){
  getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
   android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT,this::navigateBack);
 }
 @Override protected void onDestroy(){synchronized(this){pairingRequest=0;}resumed=false;if(updateDialog!=null){updateDialog.setOnDismissListener(null);updateDialog.dismiss();updateDialog=null;}if(updates!=null)updates.detach(this);if(gallery!=null)gallery.close();if(notifications!=null)notifications.close(this);NetworkChanges.stop(this);if(chooser!=null){chooser.onReceiveValue(null);chooser=null;}queue.shutdownNow();if(view!=null){view.removeJavascriptInterface("Claudex");view.destroy();view=null;}super.onDestroy();}
}
