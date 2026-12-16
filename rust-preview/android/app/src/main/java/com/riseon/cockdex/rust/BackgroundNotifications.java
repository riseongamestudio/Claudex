package com.riseon.cockdex.rust;

import android.app.*;
import android.content.*;
import android.content.pm.ServiceInfo;
import android.net.ConnectivityManager;
import android.net.Network;
import android.os.*;

/** User-enabled cross-device message delivery; never started from boot or a background receiver. */
public final class BackgroundNotifications extends Service {
 private static final String CHANNEL="cockdex_background_v1",STOP="com.riseon.cockdex.rust.STOP_NOTICES";
 private static final int ID=7128;
 private static volatile boolean running;
 private static volatile String error="";
 private MobileNotifications notifications;
 private ConnectivityManager connectivity;
 private ConnectivityManager.NetworkCallback networkCallback;
 private final SharedPreferences.OnSharedPreferenceChangeListener listener=(prefs,key)->{
  if(!"cursor".equals(key)&&notifications!=null&&!notifications.backgroundRequested())stopSelf();
 };
 static boolean isRunning(){return running;}
 static String lastError(){return error;}
 static void stop(Context context){context.stopService(new Intent(context,BackgroundNotifications.class));}
 // Call only while the Activity is resumed (including an explicit permission result).
 static void reconcile(Activity activity){
  if(!MobileNotifications.get(activity).backgroundRequested()){stop(activity);error="";return;}
  if(running)return;
  try{activity.startForegroundService(new Intent(activity,BackgroundNotifications.class));error="";}
  catch(RuntimeException denied){error="Android chưa cho phép chạy thông báo nền. Hãy mở lại ứng dụng và kiểm tra quyền thông báo.";}
 }
 @Override public void onCreate(){super.onCreate();notifications=MobileNotifications.get(this);getSharedPreferences("native-notifications-v1",0).registerOnSharedPreferenceChangeListener(listener);}
 @Override public int onStartCommand(Intent intent,int flags,int startId){
  if(intent!=null&&STOP.equals(intent.getAction())){
   getSharedPreferences("native-notifications-v1",0).edit().putBoolean("background",false).commit();
   stopSelf();return START_NOT_STICKY;
  }
  if(!notifications.backgroundRequested()){stopSelf();return START_NOT_STICKY;}
  try{
   NotificationManager manager=(NotificationManager)getSystemService(NOTIFICATION_SERVICE);
   if(manager.getNotificationChannel(CHANNEL)==null){NotificationChannel channel=new NotificationChannel(CHANNEL,"Kết nối thông báo nền",NotificationManager.IMPORTANCE_LOW);channel.setSound(null,null);channel.enableVibration(false);manager.createNotificationChannel(channel);}
   Intent open=new Intent(this,MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP|Intent.FLAG_ACTIVITY_SINGLE_TOP);
   PendingIntent tap=PendingIntent.getActivity(this,0,open,PendingIntent.FLAG_UPDATE_CURRENT|PendingIntent.FLAG_IMMUTABLE);
   PendingIntent stop=PendingIntent.getService(this,0,new Intent(this,BackgroundNotifications.class).setAction(STOP),PendingIntent.FLAG_UPDATE_CURRENT|PendingIntent.FLAG_IMMUTABLE);
   Notification notice=new Notification.Builder(this,CHANNEL).setSmallIcon(android.R.drawable.stat_notify_chat).setContentTitle("Thông báo Cockdex đang bật")
    .setContentText("Nhận câu hỏi và kết quả khi ứng dụng ở nền.").setContentIntent(tap).setOngoing(true).setOnlyAlertOnce(true)
    .setVisibility(Notification.VISIBILITY_PRIVATE).setCategory(Notification.CATEGORY_SERVICE)
    .addAction(new Notification.Action.Builder(null,"Tắt thông báo nền",stop).build()).build();
   if(Build.VERSION.SDK_INT>=34)startForeground(ID,notice,ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING);else startForeground(ID,notice);
   MainActivity.initRemote(getApplicationContext());
   if(networkCallback==null)try{connectivity=(ConnectivityManager)getSystemService(CONNECTIVITY_SERVICE);networkCallback=new ConnectivityManager.NetworkCallback(){
    @Override public void onAvailable(Network network){MainActivity.networkChanged();}
    @Override public void onLost(Network network){MainActivity.networkChanged();}
   };connectivity.registerDefaultNetworkCallback(networkCallback);}catch(RuntimeException unavailable){networkCallback=null;}
   running=true;error="";notifications.background(true);return START_STICKY;
  }catch(RuntimeException denied){error="Android đã dừng thông báo nền. Kiểm tra quyền và mở lại ứng dụng để thử lại.";stopSelf();return START_NOT_STICKY;}
 }
 @Override public void onDestroy(){running=false;if(notifications!=null)notifications.background(false);if(connectivity!=null&&networkCallback!=null)try{connectivity.unregisterNetworkCallback(networkCallback);}catch(RuntimeException ignored){}getSharedPreferences("native-notifications-v1",0).unregisterOnSharedPreferenceChangeListener(listener);stopForeground(STOP_FOREGROUND_REMOVE);super.onDestroy();}
 @Override public void onTimeout(int startId,int type){stopSelf();}
 @Override public IBinder onBind(Intent intent){return null;}
}
