package com.riseon.cockdex;

import android.app.*;
import android.content.*;
import android.content.pm.ServiceInfo;
import android.os.*;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.concurrent.*;
import org.json.*;

/** Background notices for a paired, opted-in client with notification permission. */
public final class NoticeService extends Service {
    /** Restore only an already enabled feed. No activity, prompt or new pairing. */
    public static final class Restore extends BroadcastReceiver {
        @Override public void onReceive(Context context, Intent intent) {
            String action=intent.getAction();
            if(!Intent.ACTION_MY_PACKAGE_REPLACED.equals(action) &&
               !Intent.ACTION_BOOT_COMPLETED.equals(action))return;
            ClaudexApplication app=(ClaudexApplication)context.getApplicationContext();
            if(running || !app.feedRequested() || app.pushReady())return;
            try {
                app.startForegroundService(new Intent(app,NoticeService.class));
                android.util.Log.i("ClaudexFeed","Restore requested after "+action);
            } catch(RuntimeException denied) {
                // Respect the OS restriction. The next user launch can retry.
                android.util.Log.w("ClaudexFeed","Restore unavailable: "+denied.getClass().getSimpleName());
            }
        }
    }
    private static final String CHANNEL="cockdex_background_v1";
    private static final String STOP="com.riseon.cockdex.STOP_FEED";
    private static final String STORE="cockdex-feed-v1";
    private static final int ID=7128;
    private static final ScheduledExecutorService SERIAL=Executors.newSingleThreadScheduledExecutor();
    static volatile boolean running;
    private static volatile long lastGoodPoll;
    static boolean receiving() {
        long last=lastGoodPoll;
        return running && last!=0 && SystemClock.elapsedRealtime()-last<32000L;
    }
    private volatile boolean closed;
    private ScheduledFuture<?> job;
    private ClaudexApplication app;
    private static native String poll(String code,String cursor);
    private static native String metrics(String code);
    /** A widget can be bound before the OS lets the notice service run.
     * This read is independent of notification permission or opt-in. */
    public static void refreshWidgetOnce(Context context) {
        try {
            ClaudexApplication app=(ClaudexApplication)context.getApplicationContext();
            String secret=app.nativeSavedPeer();
            if(secret==null)return;
            String owner=ClaudexApplication.peerOwner(secret);
            if(!app.acceptsNoticeOwner(owner))return;
            System.loadLibrary("claudex_native_ui");
            String snapshot=metrics(secret);
            if(snapshot!=null && app.acceptsNoticeOwner(owner)) {
                org.json.JSONArray chats = new JSONObject(snapshot).optJSONArray("chats");
                if (chats != null) app.cacheNoticeSources(owner, chats.toString());
                com.riseon.cockdex.rust.NativeStatsWidgetV2.refreshFromJson(app,snapshot,owner);
                app.reconcileQuestions(snapshot,owner);
            }
        } catch(Exception|LinkageError e) {
            android.util.Log.w("ClaudexWidget","Refresh unavailable: "+e.getClass().getSimpleName());
        }
    }
    static String digest(String value) throws Exception {
        return android.util.Base64.encodeToString(MessageDigest.getInstance("SHA-256").digest(value.getBytes(StandardCharsets.UTF_8)),android.util.Base64.NO_WRAP|android.util.Base64.URL_SAFE);
    }
    @Override public android.os.IBinder onBind(Intent intent){return null;}
    @Override public int onStartCommand(Intent intent,int flags,int startId) {
        app=(ClaudexApplication)getApplication();
        if(intent!=null && STOP.equals(intent.getAction())){
            app.disableBackground();
            stopSelf();return START_NOT_STICKY;
        }
        if(!app.feedRequested() || app.pushReady()){stopSelf();return START_NOT_STICKY;}
        try{
            NotificationManager nm=getSystemService(NotificationManager.class);
            NotificationChannel ch=new NotificationChannel(CHANNEL,"Kết nối thông báo nền",NotificationManager.IMPORTANCE_LOW);
            ch.setSound(null,null);ch.enableVibration(false);nm.createNotificationChannel(ch);
            PendingIntent open=PendingIntent.getActivity(this,0,new Intent(this,NativeActivity.class).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP|Intent.FLAG_ACTIVITY_SINGLE_TOP),PendingIntent.FLAG_IMMUTABLE);
            PendingIntent stop=PendingIntent.getService(this,0,new Intent(this,NoticeService.class).setAction(STOP),PendingIntent.FLAG_IMMUTABLE);
            Notification n=new Notification.Builder(this,CHANNEL).setContentTitle("Claudex").setContentText("Đang theo dõi câu hỏi và kết quả")
                .setSmallIcon(app.notificationIcon()).setOngoing(true).setOnlyAlertOnce(true).setContentIntent(open)
                .addAction(new Notification.Action.Builder(null,"Tắt thông báo nền",stop).build()).build();
            if(Build.VERSION.SDK_INT>=34)startForeground(ID,n,ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING);
            else startForeground(ID,n);
            System.loadLibrary("claudex_native_ui");
            running=true;
            if(job==null)job=SERIAL.scheduleWithFixedDelay(this::update,0,12,TimeUnit.SECONDS);
            return START_STICKY;
        }catch(RuntimeException|LinkageError e){
            android.util.Log.w("ClaudexFeed","start failed: "+e.getClass().getSimpleName());
            stopSelf();return START_NOT_STICKY;
        }
    }
    // FCM hints may expire, arrive out of order, or disappear. Only advance
    // the durable cursor from a complete authenticated feed page. One lock
    // serializes this worker with the foreground fallback during handover.
    static synchronized void catchUp(ClaudexApplication app){
        try{
            if(!app.feedRequested())return;
            String secret=app.nativeSavedPeer();
            if(secret==null)return;
            System.loadLibrary("claudex_native_ui");
            SharedPreferences prefs=app.getSharedPreferences(STORE,MODE_PRIVATE);
            String owner=digest(secret);
            String cursor=owner.equals(prefs.getString("owner",""))?prefs.getString("cursor",""):"";
            String raw=poll(secret,cursor);
            if(!app.feedRequested() || !secret.equals(app.nativeSavedPeer()))return;
            if(raw==null){lastGoodPoll=0;return;}
            JSONObject reply=new JSONObject(raw);
            String next=reply.getString("cursor");
            if(next.isEmpty() || next.length()>256){lastGoodPoll=0;return;}
            JSONArray events=reply.getJSONArray("events");
            if(events.length()>64){lastGoodPoll=0;return;}
            for(int i=0;i<events.length() && !reply.optBoolean("reset");i++){
                JSONObject e=events.getJSONObject(i);
                String kind=e.getString("kind"),thread=e.getString("thread");
                if(!(kind.equals("question") || kind.equals("completed") || kind.equals("worker_failure")) || !thread.matches("[a-fA-F0-9-]{36}"))continue;
                String tag=digest(owner+"|"+thread+"|"+kind+"|"+e.getString("id"));
                if(!app.feedRequested())return;
                app.notifyFeed(tag,thread,e.optString("title","Claudex"),e.optString("body",""),kind.equals("question"),ClaudexApplication.peerOwner(secret),e.optString("source_kind", ""),
                        e.has("app_owner") ? e.optString("app_owner") : null, "worker_failure".equals(kind));
            }
            if(!app.feedRequested() || !secret.equals(app.nativeSavedPeer()))return;
            if(!prefs.edit().putString("owner",owner).putString("cursor",next).commit())return;
            lastGoodPoll=SystemClock.elapsedRealtime();
            if(!running)android.util.Log.i("ClaudexFeed","Background catch-up committed");
        }catch(Exception|LinkageError e){
            lastGoodPoll=0;
            android.util.Log.w("ClaudexFeed","read failed: "+e.getClass().getSimpleName());
        }
    }
    private void update(){
        if(closed || !app.feedRequested() || app.pushReady()){stopSelf();return;}
        catchUp(app);
        if(!closed && app.feedRequested())refreshWidgetOnce(app);
    }
    @Override public void onDestroy(){
        closed=true;running=false;lastGoodPoll=0;
        if(job!=null)job.cancel(false);
        stopForeground(STOP_FOREGROUND_REMOVE);
        super.onDestroy();
    }
}
