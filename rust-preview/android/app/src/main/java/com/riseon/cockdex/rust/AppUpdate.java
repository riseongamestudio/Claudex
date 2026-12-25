package com.riseon.cockdex.rust;

import android.app.Activity;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.lang.ref.WeakReference;
import java.security.MessageDigest;
import java.util.HashSet;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import javax.net.ssl.HttpsURLConnection;
import org.json.JSONObject;

/** Application-owned download survives Activity recreation; only Android's installer installs. */
public final class AppUpdate {
 /** Everything given to others is signed with this; Android installs nothing else over it. */
 private static final String OFFICIAL="7da537215de5e2af1bfbaa0f91708fd3baa464dc832af17fba90368e5ff2d2a5";
 static final int SOURCE_PERMISSION=75,INSTALL=76;
 interface Observer {void updateChanged(String message,boolean actionable,String state);void updateReady();}
 private static AppUpdate singleton;
 static synchronized AppUpdate get(Context context){if(singleton==null)singleton=new AppUpdate(context.getApplicationContext());return singleton;}
 private final Context context;
 private final SharedPreferences prefs;
 private final ExecutorService io=Executors.newSingleThreadExecutor(r->{Thread t=new Thread(r,"claudex-update");t.setDaemon(true);return t;});
 private final Handler main=new Handler(Looper.getMainLooper());
 private final AtomicBoolean busy=new AtomicBoolean();
 private WeakReference<Observer> observer=new WeakReference<>(null);
 private volatile ReleaseCheck.Update candidate;
 private volatile boolean ready;
 private volatile boolean installerOpen;
 private volatile String state="idle",message="";
 private volatile long askedAt;
 /** What the settings show, after doing what was pressed there: "check", "go" or nothing. */
 public static String screen(Context context,Activity activity,String act){
  AppUpdate update=get(context);
  update.settle(activity);
  if("check".equals(act))update.check();
  else if(!"go".equals(act))update.nextCheckDelay();
  else if(!update.ready)update.download();
  else if(activity!=null)update.main.post(()->update.install(activity));
  try{
   return new JSONObject().put("current",context.getPackageManager().getPackageInfo(context.getPackageName(),0).versionName)
    .put("version",update.version()).put("message",update.message).put("ready",update.ready).put("busy",update.isBusy()).toString();
  }catch(Exception unavailable){return null;}
 }
 /** A NativeActivity is not told how Android's own screens ended, only that it is in front again. */
 private void settle(Activity activity){
  if(activity==null||!activity.hasWindowFocus()||android.os.SystemClock.elapsedRealtime()-askedAt<2000)return;
  if(installerOpen)activityResult(INSTALL,Activity.RESULT_CANCELED);
  else if(ready&&prefs.getBoolean("permissionPending",false)){
   activityResult(SOURCE_PERMISSION,Activity.RESULT_OK);
   if(context.getPackageManager().canRequestPackageInstalls())main.post(()->install(activity));
  }
 }
 private AppUpdate(Context context){
  this.context=context;prefs=context.getSharedPreferences("verified-app-update",Context.MODE_PRIVATE);
  // A process-death-interrupted download is never resumed or offered as a complete APK.
  File partial=new File(directory(),"download.part.apk");if(partial.exists())partial.delete();
  try{candidate=ReleaseCheck.Update.parse(new JSONObject(prefs.getString("candidate","")));
   if(!ReleaseCheck.newer(candidate.version,context.getPackageManager().getPackageInfo(context.getPackageName(),0).versionName)){discard();return;}
   ready=apk(context).isFile()&&apk(context).length()==candidate.size;state=ready?"ready":"available";message=ready?"Đã tải bản "+candidate.version+". Nhấn để xác minh và cài đặt.":"Bản "+candidate.version+" chưa tải hoàn tất. Nhấn để tải lại.";}
  catch(Exception ignored){candidate=null;ready=false;}
 }
 static File apk(Context context){return new File(new File(context.getFilesDir(),"app-update"),"verified.apk");}
 private File directory(){return new File(context.getFilesDir(),"app-update");}
 void attach(Observer next){observer=new WeakReference<>(next);publish();}
 void detach(Observer previous){if(observer.get()==previous)observer.clear();}
 private void publish(){main.post(()->{Observer current=observer.get();if(current!=null)current.updateChanged(message,candidate!=null&&!busy.get()&&!installerOpen,state);});}
 private void status(String next,String text){state=next;message=text;publish();}
 boolean isBusy(){return busy.get()||installerOpen;}
 boolean isReady(){return ready;}
 String version(){ReleaseCheck.Update selected=candidate;return selected==null?"":selected.version;}
 private volatile long lastCheck;
 private volatile long retryAt;
 long retryDelay(){return Math.max(0,retryAt-System.currentTimeMillis());}
 long nextCheckDelay(){
  long remaining=retryDelay();
  if(remaining>0)return remaining;
  final long interval=6L*60*60*1000;
  long elapsed=android.os.SystemClock.elapsedRealtime();
  if(retryAt==0&&lastCheck>0&&elapsed-lastCheck<interval)return interval-(elapsed-lastCheck);
  if(isBusy()||ready)return 60000;
  check();
  return interval;
 }
 void check(){
  if(retryDelay()>0){publish();return;}
  if(installerOpen)return;
  if(!busy.compareAndSet(false,true))return;
  retryAt=0;
  lastCheck=android.os.SystemClock.elapsedRealtime();
  status("checking","Đang kiểm tra bản cập nhật…");
  io.execute(()->{try{
   String current=context.getPackageManager().getPackageInfo(context.getPackageName(),0).versionName;
   if(!"com.riseon.cockdex".equals(context.getPackageName())){
    status("idle","Bản kiểm thử riêng không cài đè được gói phát hành.");return;
   }
   int flags=Build.VERSION.SDK_INT>=28?PackageManager.GET_SIGNING_CERTIFICATES:PackageManager.GET_SIGNATURES;
   if(!signers(context.getPackageManager().getPackageInfo(context.getPackageName(),flags)).contains(OFFICIAL)){
    discard();status("idle","Bản thử nghiệm, cài trực tiếp từ máy tính. Không nhận gói phát hành trên GitHub.");return;
   }
   ReleaseCheck.Result result=ReleaseCheck.check(current);
   ReleaseCheck.Update found=result.update;
   ReleaseCheck.Update previous=candidate;
   if(found==null){discard();status("idle","Chưa có bản mới · "+current+" · Kênh "+(result.preview?"thử nghiệm":"ổn định"));}
   else{
    if(previous==null||!previous.sha256.equals(found.sha256)){discard();}
    candidate=found;persist();
    status(ready?"ready":"available",ready?"Bản "+found.version+" đã tải. Nhấn để cài đặt.":"Có bản "+found.version+" • tải và cài trong ứng dụng");
   }
  }catch(ReleaseCheck.RateLimited limit){
   retryAt=limit.retryAt;
   String at=new java.text.SimpleDateFormat("HH:mm:ss",java.util.Locale.ROOT).format(new java.util.Date(retryAt));
   status(ready?"ready":"error","GitHub đã hết hạn mức kiểm tra cập nhật. Tự thử lại lúc "+at+" khi mở ứng dụng.");
  }catch(Exception failure){status(ready?"ready":"error","Không kiểm tra được bản cập nhật. Hãy kiểm tra mạng rồi thử lại.");}
  finally{busy.set(false);publish();}});
 }
 void download(){
  if(installerOpen)return;
  final ReleaseCheck.Update selected=candidate;
  if(selected==null||!busy.compareAndSet(false,true))return;
  ready=false;status("downloading","Đang tải bản "+selected.version+"…");
  io.execute(()->{
   File partial=new File(directory(),"download.part.apk");HttpsURLConnection connection=null;
   try{
    if(!directory().isDirectory()&&!directory().mkdirs())throw new IOException("Cannot create update directory");
    if(directory().getUsableSpace()<selected.size+16L*1024*1024)throw new IOException("Insufficient storage");
    connection=ReleaseCheck.open(selected.url);long declared=connection.getContentLengthLong();
    if(declared>=0&&declared!=selected.size)throw new IOException("APK size header mismatch");
    try(InputStream input=connection.getInputStream();FileOutputStream output=new FileOutputStream(partial)){
     UpdateIntegrity.transfer(input,output,selected.size,selected.sha256,count->status("downloading","Đang tải bản "+selected.version+" • "+(count*100/selected.size)+"%"));
     output.flush();output.getFD().sync();
    }
    status("verifying","Đang xác minh gói, phiên bản và chữ ký…");verify(partial,selected);
    java.nio.file.Files.move(partial.toPath(),apk(context).toPath(),java.nio.file.StandardCopyOption.REPLACE_EXISTING,java.nio.file.StandardCopyOption.ATOMIC_MOVE);
    ready=true;persist();status("ready","Đã xác minh bản "+selected.version+". Sẵn sàng cài đặt.");
   }catch(Exception failure){ready=false;status("error","Không tải hoặc xác minh được APK. Kiểm tra mạng, dung lượng rồi thử lại.");}
   finally{if(connection!=null)connection.disconnect();if(partial.exists())partial.delete();busy.set(false);publish();if(ready)main.post(()->{Observer current=observer.get();if(current!=null)current.updateReady();});}
  });
 }
 /** Invoked only from the explicit native install confirmation. No automatic permission changes. */
 void install(Activity activity){
  if(!ready||busy.get()||installerOpen||activity.isFinishing()||activity.isDestroyed())return;
  askedAt=android.os.SystemClock.elapsedRealtime();
  if(!context.getPackageManager().canRequestPackageInstalls()){
   prefs.edit().putBoolean("permissionPending",true).commit();
   try{activity.startActivityForResult(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,Uri.parse("package:"+context.getPackageName())),SOURCE_PERMISSION);status("permission","Cho phép cài từ Claudex, rồi quay lại xác nhận cài đặt.");}
   catch(Exception failure){prefs.edit().remove("permissionPending").commit();status("ready","Không mở được quyền cài ứng dụng. Bản đã xác minh vẫn được giữ.");}
   return;
  }
  if(!busy.compareAndSet(false,true))return;
  status("verifying","Đang kiểm tra lại APK trước khi mở trình cài đặt Android…");
  WeakReference<Activity> owner=new WeakReference<>(activity);
  io.execute(()->{try{
   verify(apk(context),candidate);
   main.post(()->{
    busy.set(false);Activity current=owner.get();
    if(current==null||current.isFinishing()||current.isDestroyed()){status("ready","APK đã xác minh. Nhấn để mở lại trình cài đặt.");return;}
    try{
     Uri uri=Uri.parse("content://"+context.getPackageName()+".updates/update.apk");
     Intent intent=new Intent(Intent.ACTION_INSTALL_PACKAGE).setDataAndType(uri,"application/vnd.android.package-archive")
      .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION).putExtra(Intent.EXTRA_RETURN_RESULT,true);
     intent.setClipData(ClipData.newRawUri("Claudex update",uri));
     askedAt=android.os.SystemClock.elapsedRealtime();installerOpen=true;current.startActivityForResult(intent,INSTALL);status("installer","Đang chờ bạn xác nhận trong trình cài đặt Android.");
    }catch(Exception failure){installerOpen=false;status("ready","Không mở được trình cài đặt Android. Nhấn để thử lại.");}
   });
  }catch(Exception failure){busy.set(false);discard();status("error","APK không còn hợp lệ hoặc khác chữ ký/phiên bản. Hãy kiểm tra và tải lại.");}});
 }
 boolean activityResult(int request,int result){
  if(request==SOURCE_PERMISSION){prefs.edit().remove("permissionPending").commit();status("ready",context.getPackageManager().canRequestPackageInstalls()?"Đã cho phép cài đặt. Nhấn để xác nhận cài bản "+version()+".":"Chưa cho phép cài đặt. APK vẫn được giữ, bạn có thể thử lại.");return true;}
  if(request==INSTALL){installerOpen=false;status("ready",result==Activity.RESULT_OK?"Android đã nhận bản cập nhật. Mở lại Claudex để dùng bản mới.":"Chưa cài đặt bản cập nhật. APK vẫn được giữ để thử lại.");return true;}
  return false;
 }
 private void persist()throws Exception{if(!prefs.edit().putString("candidate",candidate.json().toString()).commit())throw new IOException("Cannot save update receipt");}
 private void discard(){ready=false;candidate=null;prefs.edit().clear().commit();File file=apk(context);if(file.exists())file.delete();}
 private static long code(PackageInfo info){return Build.VERSION.SDK_INT>=28?info.getLongVersionCode():info.versionCode;}
 private static Set<String> signers(PackageInfo info)throws Exception{
  Signature[] values=Build.VERSION.SDK_INT>=28&&info.signingInfo!=null?info.signingInfo.getApkContentsSigners():info.signatures;
  if(values==null||values.length==0)throw new IOException("Missing APK signing certificates");
  Set<String> out=new HashSet<>();for(Signature value:values)out.add(hex(MessageDigest.getInstance("SHA-256").digest(value.toByteArray())));return out;
 }
 private void verify(File file,ReleaseCheck.Update update)throws Exception{
  if(update==null)throw new IOException("Missing update metadata");
  UpdateIntegrity.verify(file,update.size,update.sha256);
  PackageManager pm=context.getPackageManager();int flags=Build.VERSION.SDK_INT>=28?PackageManager.GET_SIGNING_CERTIFICATES:PackageManager.GET_SIGNATURES;
  PackageInfo installed=pm.getPackageInfo(context.getPackageName(),flags),archive=pm.getPackageArchiveInfo(file.getAbsolutePath(),flags);
  if(archive==null||!context.getPackageName().equals(archive.packageName)||!update.version.equals(archive.versionName)||code(archive)<=code(installed)||
     archive.applicationInfo==null||(archive.applicationInfo.flags&android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE)!=0||!signers(installed).equals(signers(archive)))throw new IOException("APK identity/version/signer mismatch");
 }
 private static String hex(byte[] bytes){StringBuilder value=new StringBuilder();for(byte b:bytes)value.append(String.format(java.util.Locale.ROOT,"%02x",b&255));return value.toString();}
}
