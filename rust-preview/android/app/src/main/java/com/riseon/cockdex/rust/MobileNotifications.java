package com.riseon.cockdex.rust;

import android.Manifest;
import android.app.*;
import android.content.*;
import android.content.pm.PackageManager;
import android.database.sqlite.*;
import android.media.AudioAttributes;
import android.net.Uri;
import android.os.Build;
import org.json.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicLong;

/** One process-wide reader shared by the visible Activity and the opt-in foreground service. */
final class MobileNotifications {
 private static MobileNotifications instance;
 static synchronized MobileNotifications get(Context context){if(instance==null){Context app=context.getApplicationContext();instance=new MobileNotifications(app,json->MainActivity.savedCall(app,json));}return instance;}
 interface Transport{String call(String json);}
 private final Context context;
 private final Transport transport;
 private final SharedPreferences prefs;
 private final SQLiteOpenHelper ledger;
 private final ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor(r->{Thread t=new Thread(r,"cockdex-notices");t.setDaemon(true);return t;});
 private final AtomicLong generation=new AtomicLong();
 private ScheduledFuture<?> task;
 private String cursor="";
 private volatile boolean visible,background;
 private final java.util.Set<Object> foregroundOwners=java.util.Collections.newSetFromMap(new java.util.IdentityHashMap<Object,Boolean>());
 private static final String QUESTIONS="cockdex_questions_v1",COMPLETED="cockdex_completed_v1",SILENT="cockdex_silent_v1";
 MobileNotifications(Context context,Transport transport){
  this.context=context.getApplicationContext();this.transport=transport;prefs=context.getSharedPreferences("native-notifications-v1",0);
  cursor=prefs.getString("cursor","");
  ledger=new SQLiteOpenHelper(this.context,"native-notifications.sqlite",null,1){public void onCreate(SQLiteDatabase db){db.execSQL("CREATE TABLE seen(id TEXT PRIMARY KEY,state TEXT NOT NULL)");}public void onUpgrade(SQLiteDatabase db,int old,int next){}};
 }
 synchronized void start(Object owner){foregroundOwners.add(owner);visible=true;updatePolling();}
 synchronized void stop(Object owner){foregroundOwners.remove(owner);visible=!foregroundOwners.isEmpty();updatePolling();}
 synchronized void background(boolean active){background=active;updatePolling();}
 private void updatePolling(){if(visible||background){if(task==null)task=worker.scheduleWithFixedDelay(this::poll,0,8,TimeUnit.SECONDS);}else{generation.incrementAndGet();if(task!=null)task.cancel(false);task=null;}}
 synchronized void connectionChanged(){generation.incrementAndGet();cursor="";prefs.edit().remove("cursor").commit();}
 // The singleton survives Activity recreation while the service owns the reader.
 void close(Object owner){stop(owner);}
 String settings(){try{return new JSONObject().put("enabled",prefs.getBoolean("enabled",false)).put("questions",prefs.getBoolean("questions",true)).put("completions",prefs.getBoolean("completions",true)).put("muted",prefs.getBoolean("muted",false)).put("background",prefs.getBoolean("background",false)).put("backgroundRunning",BackgroundNotifications.isRunning()).put("backgroundError",BackgroundNotifications.lastError()).put("permission",allowed()).put("foregroundOnly",!prefs.getBoolean("background",false)).toString();}catch(Exception e){return "{}";}}
 String configure(String raw){try{JSONObject patch=new JSONObject(raw);SharedPreferences.Editor edit=prefs.edit();java.util.Iterator<String> keys=patch.keys();while(keys.hasNext()){String key=keys.next();if(!java.util.Arrays.asList("enabled","questions","completions","muted","background").contains(key)||!(patch.get(key) instanceof Boolean))throw new Exception();edit.putBoolean(key,patch.getBoolean(key));}if(!edit.commit())throw new Exception();return settings();}catch(Exception e){return "{\"error\":\"Không lưu được cài đặt thông báo.\"}";}}
 boolean backgroundRequested(){return prefs.getBoolean("enabled",false)&&prefs.getBoolean("background",false)&&allowed()&&MainActivity.hasSavedConnection(context);}
 boolean allowed(){return (Build.VERSION.SDK_INT<33||context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)==PackageManager.PERMISSION_GRANTED)&&((NotificationManager)context.getSystemService(Context.NOTIFICATION_SERVICE)).areNotificationsEnabled();}
 private boolean active(){return visible||background;}
 private void poll(){
  if(background&&!backgroundRequested())BackgroundNotifications.stop(context);
  if(!active()||!prefs.getBoolean("enabled",false)||!allowed())return;long gen=generation.get();String before; synchronized(this){before=cursor;}
  try{JSONObject response=new JSONObject(transport.call(new JSONObject().put("action","notices").put("cursor",before).toString()));if(response.has("error")||!response.has("cursor")||gen!=generation.get()||!active())return;
   JSONArray events=response.optJSONArray("events");if(events!=null)for(int i=0;i<Math.min(events.length(),64);i++){if(gen!=generation.get()||!active())return;notifyEvent(events.getJSONObject(i));}
   synchronized(this){if(gen==generation.get()){cursor=response.getString("cursor");prefs.edit().putString("cursor",cursor).commit();}}
  }catch(Exception ignored){/* Read-only RPC retries while a foreground owner remains. */}
 }
 private void channels(NotificationManager manager){
  AudioAttributes audio=new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_NOTIFICATION).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build();
  for(String id:new String[]{QUESTIONS,COMPLETED,SILENT})if(manager.getNotificationChannel(id)==null){NotificationChannel c=new NotificationChannel(id,id.equals(QUESTIONS)?"Câu hỏi cần trả lời":id.equals(COMPLETED)?"Hoàn thành tác vụ":"Thông báo im lặng",id.equals(QUESTIONS)?NotificationManager.IMPORTANCE_HIGH:id.equals(COMPLETED)?NotificationManager.IMPORTANCE_DEFAULT:NotificationManager.IMPORTANCE_LOW);c.setSound(id.equals(SILENT)?null:Uri.parse("content://"+context.getPackageName()+".sounds/"+(id.equals(QUESTIONS)?"question.wav":"completed.wav")),audio);manager.createNotificationChannel(c);}
 }
 private void notifyEvent(JSONObject event)throws Exception{
  String kind=event.getString("kind"),id=event.getString("id"),thread=event.getString("thread");if(!java.util.Arrays.asList("question","completed").contains(kind)||id.isEmpty()||id.length()>512||thread.length()>512)return;
  String key=thread+"\n"+kind+"\n"+id;SQLiteDatabase db=ledger.getWritableDatabase();ContentValues row=new ContentValues();row.put("id",key);row.put("state","reserved");if(db.insertWithOnConflict("seen",null,row,SQLiteDatabase.CONFLICT_IGNORE)==-1)return;
  boolean enabled=prefs.getBoolean("enabled",false)&&prefs.getBoolean(kind.equals("question")?"questions":"completions",true);
  String status="suppressed";
  if(enabled&&allowed())try{NotificationManager manager=(NotificationManager)context.getSystemService(Context.NOTIFICATION_SERVICE);channels(manager);boolean muted=prefs.getBoolean("muted",false);
   Intent target=new Intent(context,MainActivity.class).setData(Uri.parse("cockdex://notice/"+Uri.encode(thread))).putExtra("noticeThread",thread).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP|Intent.FLAG_ACTIVITY_SINGLE_TOP);
   PendingIntent tap=PendingIntent.getActivity(context,0,target,PendingIntent.FLAG_IMMUTABLE|PendingIntent.FLAG_UPDATE_CURRENT);
   String title=event.optString("title","Cockdex");if(title.length()>180)title=title.substring(0,180);
   Notification.Builder builder=new Notification.Builder(context,muted?SILENT:kind.equals("question")?QUESTIONS:COMPLETED).setSmallIcon(kind.equals("question")?android.R.drawable.stat_notify_chat:android.R.drawable.ic_dialog_info).setContentTitle(title).setContentText(kind.equals("question")?"Mở hội thoại để trả lời câu hỏi đang chờ.":"Phiên đã hoàn tất lượt xử lý.").setContentIntent(tap).setAutoCancel(true).setOnlyAlertOnce(true).setVisibility(Notification.VISIBILITY_PRIVATE);
   if(muted)builder.setGroup("cockdex_muted").setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY);
   manager.notify(key,1,builder.build());status="submitted";
  }catch(Exception e){status="uncertain";}
  ContentValues done=new ContentValues();done.put("state",status);db.update("seen",done,"id=?",new String[]{key});
 }
}
