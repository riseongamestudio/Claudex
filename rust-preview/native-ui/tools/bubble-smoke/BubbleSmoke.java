package com.riseon.cockdex.bubbleqa;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.net.Uri;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.FileOutputStream;
import java.lang.reflect.Field;
import java.util.TreeMap;
import java.util.ArrayList;
import java.util.concurrent.atomic.AtomicReference;
import org.json.JSONObject;

/** Separate, signed instrumentation APK. Exercise the actual non-exported
 * bubble with a single explicit conversation. No sends, replies or settings. */
public final class BubbleSmoke extends Instrumentation {
    private final Bundle report = new Bundle();
    private Activity activity;
    private String session;
    private long photoPosition;
    private boolean testNotice;
    private ScrollView scroll;
    private ViewGroup messages;
    private TreeMap<Long, ViewGroup> cards;
    private TreeMap<Long, JSONObject> rows;
    private TreeMap<Long, ViewGroup> groups;
    private View anchor;
    private long first;
    private int offset;
    private int worst, beforeCorrection, drawCount;
    private boolean watching;

    @Override public void onCreate(Bundle args) {
        super.onCreate(args);
        session=args.getString("thread");
        testNotice="notice".equals(args.getString("mode"));
        photoPosition=Long.parseLong(args.getString("photoPosition","-1"));
        start();
    }
    private Object field(String name) {
        try {
            Field f=activity.getClass().getSuperclass().getDeclaredField(name);
            f.setAccessible(true);
            return f.get(activity);
        } catch (Exception e) { throw new AssertionError("missing "+name); }
    }
    private void require(boolean ok,String stage) {
        if(!ok) throw new AssertionError(stage);
    }
    private Object member(Object target,String name) {
        try {
            Field f=target.getClass().getDeclaredField(name);
            f.setAccessible(true);
            return f.get(target);
        } catch(Exception error){throw new AssertionError("missing test field "+name);}
    }

    // Jump to an old page by the caller's verified position, rather than
    // issuing thousands of sequential reads in a live session. The Activity
    // performs the real history request, identity checks, decode and render.
    @SuppressWarnings("unchecked")
    private void exercisePhoto() throws Exception {
        final Class<?> base=activity.getClass().getSuperclass();
        Field cursor=base.getDeclaredField("first");cursor.setAccessible(true);
        java.lang.reflect.Method refresh=base.getDeclaredMethod("refresh",boolean.class);
        refresh.setAccessible(true);
        final boolean[] requested={false};
        for(int i=0;i<150&&!requested[0];i++) {
            ui(() -> {
                if((Boolean)field("loading"))return;
                if(!rows.containsKey(photoPosition)) {
                    try {
                        cursor.setLong(activity,photoPosition+1);
                        refresh.invoke(activity,true);
                    } catch(Exception error){throw new AssertionError("seek history");}
                }
                requested[0]=true;
            });
            SystemClock.sleep(100);
        }
        require(requested[0],"idle history");
        final View[] tile={null};
        for(int i=0;i<160 && tile[0]==null;i++) {
            SystemClock.sleep(100);
            ui(() -> {
                ViewGroup card=cards.get(photoPosition);
                if(card==null||card.getHeight()==0)return;
                require(rows.get(photoPosition).optInt("images")>0,"real image row");
                TreeMap<Long,ArrayList<View>> tiles=(TreeMap<Long,ArrayList<View>>)field("mediaTiles");
                tile[0]=tiles.get(photoPosition).get(0);
                android.graphics.Rect r=new android.graphics.Rect();
                tile[0].getDrawingRect(r);
                scroll.offsetDescendantRectToMyCoords(tile[0],r);
                scroll.scrollTo(0,Math.max(0,r.top-scroll.getHeight()/3));
            });
        }
        require(tile[0]!=null,"image row present");
        final int[] anchorY={-1};
        final boolean[] opened={false};
        for(int i=0;i<250&&!opened[0];i++){
            SystemClock.sleep(100);
            ui(() -> {
                require(!(Boolean)member(tile[0],"failed"),"image thumbnail unavailable");
                Bitmap b=(Bitmap)member(tile[0],"bitmap");if(b==null)return;
                require(!b.isRecycled()&&b.getWidth()==b.getHeight()&&b.getWidth()>=tile[0].getWidth(),"thumbnail resolution");
                report.putInt("tilePixels",b.getWidth());
                anchorY[0]=scroll.getScrollY();
                require(tile[0].performClick(),"tile click");
                opened[0]=true;
            });
        }
        require(opened[0],"tile timeout");
        final View[] viewer={null};
        for(int i=0;i<200&&viewer[0]==null;i++){
            SystemClock.sleep(100);
            ui(() -> {
                View v=(View)field("imageViewer");if(v==null)return;
                Bitmap b=(Bitmap)member(v,"bitmap");if(b==null)return;
                require(v.isShown()&&b.getWidth()>0&&b.getHeight()>0,"viewer bitmap");
                report.putString("viewerPixels",b.getWidth()+"x"+b.getHeight());
                viewer[0]=v;
            });
        }
        require(viewer[0]!=null,"full decode timeout");
        ui(() -> {
            View v=viewer[0];
            long now=SystemClock.uptimeMillis();
            for(int i=0;i<2;i++)for(int action=0;action<2;action++){
                android.view.MotionEvent event=android.view.MotionEvent.obtain(now+i*80,now+i*80+action*20,action,v.getWidth()/2f,v.getHeight()/2f,0);
                v.dispatchTouchEvent(event);event.recycle();
            }
        });
        SystemClock.sleep(360);
        ui(() -> {
            float z=(Float)member(viewer[0],"zoom");
            report.putFloat("doubleTapZoom",z);
            require(z>2f,"double tap zoom");
            View v=viewer[0];
            long now=SystemClock.uptimeMillis();
            float start=(Float)member(v,"offsetY");
            for(int i=0;i<5;i++){
                int action=i==0?0:i==4?1:2;
                android.view.MotionEvent event=android.view.MotionEvent.obtain(now,now+16*i,action,v.getWidth()/2f,v.getHeight()/2f-55*i,0);
                v.dispatchTouchEvent(event);event.recycle();
            }
            float pan=Math.abs((Float)member(v,"offsetY")-start);
            report.putFloat("panPixels",pan);
            require(pan>60,"pan at zoom");
        });
        SystemClock.sleep(380);
        ui(() -> {
            View v=viewer[0];
            long now=SystemClock.uptimeMillis();
            for(int i=0;i<2;i++)for(int action=0;action<2;action++){
                android.view.MotionEvent event=android.view.MotionEvent.obtain(now+i*80,now+i*80+action*20,action,v.getWidth()/2f,v.getHeight()/2f,0);
                v.dispatchTouchEvent(event);event.recycle();
            }
        });
        SystemClock.sleep(360);
        ui(() -> {
            float zoom=(Float)member(viewer[0],"zoom");
            report.putFloat("resetZoom",zoom);
            require(zoom==1f&&Math.abs((Float)member(viewer[0],"offsetY"))<1,"return to fit");
            android.app.Dialog dialog=(android.app.Dialog)field("imageDialog");
            require(dialog.isShowing(),"viewer open");
            dialog.onBackPressed();
        });
        SystemClock.sleep(400);
        ui(() -> {
            require(field("imageDialog")==null&&activity.hasWindowFocus(),"back to conversation");
            int drift=scroll.getScrollY()-anchorY[0];
            report.putInt("viewerReturnDrift",drift);
            require(drift==0,"viewer return anchor");
        });
    }
    private void ui(Runnable code) {
        AtomicReference<Throwable> error=new AtomicReference<>();
        runOnMainSync(() -> {
            try { code.run(); }
            catch (Throwable e) { error.set(e); }
        });
        if(error.get()!=null) throw new AssertionError(error.get());
    }
    private void capture(String name) {
        View v=activity.findViewById(android.R.id.content);
        require(activity.hasWindowFocus() && v.isShown(),"bubble focus");
        Bitmap b=Bitmap.createBitmap(v.getWidth(),v.getHeight(),Bitmap.Config.ARGB_8888);
        v.draw(new Canvas(b));
        try (FileOutputStream out=activity.openFileOutput("bubbleqa-"+name+".png",Context.MODE_PRIVATE)) {
            b.compress(Bitmap.CompressFormat.PNG,100,out);
        } catch(Exception e) { throw new AssertionError("frame"); }
        finally { b.recycle(); }
    }
    private int top(View v) { return messages.getTop()+v.getTop()-scroll.getScrollY(); }
    private Button toggle(ViewGroup card) {
        return (Button)((ViewGroup)card.getChildAt(0)).getChildAt(1);
    }
    private Button groupToggle(ViewGroup group) { return (Button)group.getChildAt(1); }
    private View firstVisible() {
        for(int i=0;i<messages.getChildCount();i++) {
            View v=messages.getChildAt(i);
            if(v.getVisibility()==View.VISIBLE && top(v)+v.getHeight()>0)return v;
        }
        return null;
    }
    private ArrayList<ViewGroup> groupChildren(ViewGroup group) {
        ArrayList<ViewGroup> children=new ArrayList<>();
        int start=messages.indexOfChild(group);
        require(start>=0,"group attached");
        for(int i=start+1;i<messages.getChildCount();i++) {
            View next=messages.getChildAt(i);
            if(groups.containsValue(next))break;
            Long id=null;
            for(Long key:cards.keySet())if(cards.get(key)==next){id=key;break;}
            require(id!=null,"group sibling mapped");
            JSONObject row=rows.get(id);
            if(row.optString("tool").isEmpty() || row.has("communication"))break;
            children.add((ViewGroup)next);
        }
        return children;
    }
    private void waitFor(boolean prepend) {
        boolean[] done={false};
        for(int i=0;i<240;i++) {
            SystemClock.sleep(100);
            ui(() -> done[0]=cards.size()>0 && scroll.getHeight()>0 &&
                    (prepend ? cards.firstKey()<first && firstVisible()!=null
                             : scroll.getScrollY()>0 && (Boolean)field("more")));
            if(done[0])return;
        }
        throw new AssertionError(prepend?"no older page":"no initial history");
    }
    private void phase(String name) {
        Bundle b=new Bundle();
        b.putString("phase", name);
        sendStatus(1,b);
    }
    private void waitDriver(String step) {
        java.io.File marker=new java.io.File(getTargetContext().getFilesDir(),"qa-notice-"+step);
        phase(step);
        for(int i=0;i<600 && !marker.exists();i++)SystemClock.sleep(100);
        require(marker.delete(),"missing driver confirmation: "+step);
    }
    private boolean clickShade(String title,int trial) throws Exception {
        android.app.UiAutomation automation=getUiAutomation(
                android.app.UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        android.accessibilityservice.AccessibilityServiceInfo config=automation.getServiceInfo();
        config.flags|=android.accessibilityservice.AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS;
        automation.setServiceInfo(config);
        try(android.os.ParcelFileDescriptor pipe=automation.executeShellCommand("cmd statusbar expand-notifications")){
            SystemClock.sleep(680);
        }
        int taps=0;
        int scrolls=0;
        boolean expanded=false;
        for(int i=0;i<22;i++) {
            android.view.accessibility.AccessibilityNodeInfo root=automation.getRootInActiveWindow();
            if(taps>0 && root!=null && !"com.android.systemui".equals(String.valueOf(root.getPackageName())))return true;
            if(root!=null && "com.android.systemui".contentEquals(String.valueOf(root.getPackageName()))) {
                int prior=taps;
                for(android.view.accessibility.AccessibilityNodeInfo node:root.findAccessibilityNodeInfosByText("Claudex")) {
                    String text=String.valueOf(node.getText());
                    String desc=String.valueOf(node.getContentDescription());
                    if(!text.contains(title) && !desc.contains(title)){
                        // Only expand a summary belonging to this application.
                        // Never activate the summary or other notifications.
                        if(!expanded && "Claudex".equals(text) && node.isVisibleToUser()){
                            android.view.accessibility.AccessibilityNodeInfo header=node.getParent();
                            for(int depth=0;depth<3 && header!=null;depth++,header=header.getParent()){
                                String res=String.valueOf(header.getViewIdResourceName());
                                if(res.endsWith("notification_stack_scroller"))break;
                                for(String selector:new String[]{"android:id/expand_button","com.android.systemui:id/expand_button","com.android.systemui:id/expand_button_container"}){
                                    for(android.view.accessibility.AccessibilityNodeInfo arrow:header.findAccessibilityNodeInfosByViewId(selector)){
                                        if(arrow.isClickable() && arrow.isVisibleToUser() && !expanded){
                                            expanded=arrow.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK);
                                            report.putBoolean("expanded"+trial,expanded);
                                        }
                                    }
                                }
                                if(expanded)break;
                            }
                        }
                        continue;
                    }
                    if(!node.isVisibleToUser()){
                        node.performAction(android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction.ACTION_SHOW_ON_SCREEN.getId());
                        continue;
                    }
                    android.graphics.Rect bounds=new android.graphics.Rect();
                    node.getBoundsInScreen(bounds);
                    if(bounds.isEmpty()) continue;
                    // Click only the row containing the unique test title. Do
                    // not save a screenshot or text of the rest of the shade.
                    SystemClock.sleep(240);
                    if(!node.refresh() || !node.isVisibleToUser() ||
                        !(String.valueOf(node.getText()).contains(title) || String.valueOf(node.getContentDescription()).contains(title)))continue;
                    android.graphics.Rect stable=new android.graphics.Rect();
                    node.getBoundsInScreen(stable);
                    if(!stable.equals(bounds))continue;
                    if(stable.top<100 || stable.bottom>2280 || stable.height()>200)continue;
                    long down=SystemClock.uptimeMillis();
                    android.view.MotionEvent press=android.view.MotionEvent.obtain(down,down,0,stable.centerX(),stable.centerY(),0);
                    press.setSource(android.view.InputDevice.SOURCE_TOUCHSCREEN);
                    require(automation.injectInputEvent(press,true),"touch down");
                    SystemClock.sleep(80);
                    android.view.MotionEvent up=android.view.MotionEvent.obtain(down,SystemClock.uptimeMillis(),1,stable.centerX(),stable.centerY(),0);
                    up.setSource(android.view.InputDevice.SOURCE_TOUCHSCREEN);
                    require(automation.injectInputEvent(up,true),"touch up");
                    press.recycle();up.recycle();
                    SystemClock.sleep(650);
                    report.putString("bounds"+trial+"_"+taps,stable.toShortString());
                    report.putInt("taps"+trial,++taps);
                    // MIUI can auto-group multiple notifications. The first
                    // tap expands the group; reacquire the exact title.
                    if(taps>=2)return true;
                    SystemClock.sleep(500);
                    break;
                }
                if(prior==taps && i%4==3 && scrolls<5) {
                    // A group can expand below the viewport. Move only the
                    // SystemUI notification stack, never enter another row.
                    for(android.view.accessibility.AccessibilityNodeInfo stack:
                            root.findAccessibilityNodeInfosByViewId("com.android.systemui:id/notification_stack_scroller")) {
                        if(!stack.isVisibleToUser())continue;
                        android.graphics.Rect box=new android.graphics.Rect();
                        stack.getBoundsInScreen(box);
                        if(box.height()<850)continue;
                        int x=box.centerX(),start=box.centerY()+300;
                        try(android.os.ParcelFileDescriptor swipe=automation.executeShellCommand(
                                "input swipe "+x+" "+start+" "+x+" "+(start-550)+" 490")){
                            SystemClock.sleep(900);
                        }
                        report.putInt("scrolls"+trial,++scrolls);
                        break;
                    }
                }
            }
            SystemClock.sleep(160);
        }
        try(android.os.ParcelFileDescriptor pipe=automation.executeShellCommand("cmd statusbar collapse")){
            SystemClock.sleep(500);
        }
        return taps>0;
    }
    private void exerciseNotice(Activity launcher, Context app, String owner) throws Exception {
        android.app.NotificationManager nm=app.getSystemService(android.app.NotificationManager.class);
        android.content.SharedPreferences prefs=app.getSharedPreferences("native-cockdex-notifications-v2",0);
        java.lang.reflect.Method post=app.getClass().getMethod("notifyFeed",String.class,String.class,
            String.class,String.class,boolean.class,String.class,String.class);
        require(nm.areNotificationsEnabled(),"notification permission");
        for(int trial=1;trial<=2;trial++) {
            waitDriver("prepare"+trial);
            require(launcher.hasWindowFocus(),"app lost focus");
            require(!prefs.contains("pending_click"),"existing click");
            for(android.service.notification.StatusBarNotification n:nm.getActiveNotifications())
                require(!("cockdex-chat-"+session).equals(n.getNotification().getShortcutId()),"existing question");
            require(!((java.util.Map<?,?>)member(app,"pendingQuestions")).containsKey(session),"pending question");
            String id=java.util.UUID.randomUUID().toString();
            String title="Claudex QA "+id.substring(0,8);
            String body="Kiểm tra mở đúng cuộc trò chuyện";
            String tag="cockdex-completed-"+id;
            try {
                post.invoke(app,id,session,title,body,false,owner,"Desktop");
                post.invoke(app,id,session,title,body,false,owner,"Desktop");
                android.app.Notification notice=null;
                for(int i=0;i<45 && notice==null;i++) {
                    SystemClock.sleep(100);
                    for(android.service.notification.StatusBarNotification n:nm.getActiveNotifications())
                        if(tag.equals(n.getTag()) && n.getId()==1) {
                            require(notice==null,"duplicate row");
                            notice=n.getNotification();
                        }
                }
                require(notice!=null && notice.contentIntent!=null,"missing notification");
                require(title.equals(notice.extras.getCharSequence(android.app.Notification.EXTRA_TITLE)) &&
                        body.equals(notice.extras.getCharSequence(android.app.Notification.EXTRA_TEXT)),"notification text");
                require(session.equals(prefs.getString("target."+id,"")),"wrong target");
                report.putBoolean("notificationPosted"+trial,true);
                SystemClock.sleep(900);
                boolean shade=clickShade(title,trial);
                for(int i=0;i<20 && prefs.contains("target."+id) && !prefs.contains("pending_click");i++)SystemClock.sleep(100);
                boolean delivered=shade && (!prefs.contains("target."+id) || prefs.contains("pending_click"));
                report.putBoolean("systemRowClicked"+trial,delivered);
                if(!delivered) {
                    require(launcher.hasWindowFocus() && prefs.contains("target."+id) && !prefs.contains("pending_click"),"unsafe fallback");
                    boolean retained=false;
                    for(android.service.notification.StatusBarNotification n:nm.getActiveNotifications())
                        if(tag.equals(n.getTag()) && n.getId()==1) retained=true;
                    require(retained,"notification already removed");
                    notice.contentIntent.send();
                }
                for(int i=0;i<100 && (prefs.contains("target."+id) || !launcher.hasWindowFocus());i++)
                    SystemClock.sleep(100);
                report.putBoolean("activityReceived"+trial,prefs.contains("pending_click") || !prefs.contains("target."+id));
                report.putBoolean("launcherFocused"+trial,launcher.hasWindowFocus());
                require(!prefs.contains("target."+id) && !prefs.contains("pending_click"),"not routed");
                require(launcher.hasWindowFocus(),"not foreground");
                report.putBoolean("oneShotConsumed"+trial,true);
                SystemClock.sleep(1400);
                waitDriver("routed"+trial);
            } finally {
                nm.cancel(tag,1);
                prefs.edit().remove("seen.completed."+id).remove("target."+id).remove("targetOwner."+id).commit();
            }
        }
    }
    @SuppressWarnings("unchecked")
    private void exercise() throws Exception {
        // Instrumentation.onCreate precedes Application.onCreate on cold starts.
        // Wait for the application's initialization on the main looper.
        waitForIdleSync();
        Context app=getTargetContext().getApplicationContext();
        String owner=(String)app.getClass().getMethod("nativePeerOwner").invoke(app);
        require(owner!=null && !owner.isEmpty(),"pairing required");
        require(java.util.UUID.fromString(session).toString().equals(session),"thread");
        Intent intent=new Intent(Intent.ACTION_VIEW,Uri.parse("cockdex://bubble/"+session))
            .setClassName(app,"com.riseon.cockdex.ClaudexApplication$NativeBubbleActivity")
            .putExtra("bubbleSession",session).putExtra("noticeOwner",owner)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        // MIUI disallows opening an embedded surface from a background app.
        // Wait for the normal launcher activity, opened externally by the test
        // driver, before exercising the private intent in the foreground.
        ActivityMonitor main=addMonitor("android.app.NativeActivity",null,false);
        Bundle ready=new Bundle();
        ready.putString("phase","waiting_for_launcher");
        sendStatus(1,ready);
        Activity launcher=waitForMonitorWithTimeout(main,18000);
        require(launcher!=null,"launcher missing");
        for(int i=0;i<80 && !launcher.hasWindowFocus();i++)SystemClock.sleep(100);
        require(launcher.hasWindowFocus(),"launcher not focused");
        if(testNotice) {exerciseNotice(launcher,app,owner);return;}
        ActivityMonitor embedded=addMonitor("com.riseon.cockdex.ClaudexApplication$NativeBubbleActivity",null,false);
        ui(() -> launcher.startActivity(intent));
        activity=waitForMonitorWithTimeout(embedded,10000);
        require(activity!=null,"bubble launch denied");
        ui(() -> {
            require(!activity.isFinishing() && session.equals(field("session")),"target");
            scroll=(ScrollView)field("scroll");
            messages=(ViewGroup)field("messages");
            cards=(TreeMap<Long,ViewGroup>)field("messageViews");
            rows=(TreeMap<Long,JSONObject>)field("rows");
            groups=(TreeMap<Long,ViewGroup>)field("groupHeaders");
        });
        waitFor(false);
        SystemClock.sleep(300);
        ui(() -> {
            int bottom=scroll.getChildAt(0).getHeight()-scroll.getHeight()-scroll.getScrollY();
            report.putInt("initialBottomPx",bottom);
            require(Math.abs(bottom)<=1,"initial position");
            Button send=(Button)field("send");
            TextView draft=(TextView)field("composer");
            int muted=send.getTextColors().getColorForState(new int[]{-android.R.attr.state_enabled},0);
            int active=send.getTextColors().getColorForState(new int[]{android.R.attr.state_enabled},0);
            require(muted!=0 && active!=0 && muted!=active,"send visual states");
            if(draft.getText().toString().trim().isEmpty())
                require(!send.isEnabled() && send.getCurrentTextColor()==muted,"empty draft disabled");
            report.putBoolean("sendDisabled",!send.isEnabled());
            int gutter=scroll.getWidth()-messages.getRight();
            require(gutter>scroll.getScrollBarSize() && gutter==messages.getLeft(),"symmetric scroll gutter");
            report.putInt("scrollGutterPx",gutter);
            report.putInt("thumbWidthPx",scroll.getScrollBarSize());
            report.putInt("initialCount",cards.size());capture("latest");
            // This listener is registered before the application's one-shot
            // anchor correction. Record both values to distinguish pending
            // layout from frames actually drawn on screen.
            scroll.getViewTreeObserver().addOnPreDrawListener(() -> {
                if(watching) beforeCorrection=Math.max(beforeCorrection,Math.abs(top(anchor)-offset));
                return true;
            });
            scroll.getViewTreeObserver().addOnDrawListener(() -> {
                if(watching) {
                    drawCount++;
                    worst=Math.max(worst,Math.abs(top(anchor)-offset));
                }
            });
        });
        if(photoPosition>=0) {exercisePhoto();return;}
        for(int page=1;page<=2;page++) {
            final int p=page;
            ui(() -> {
                require((Boolean)field("more"),"more expected");
                first=cards.firstKey();
                int target=Math.min(scroll.getHeight(),scroll.getScrollY()/2);
                require(target>0,"prefetch before reaching zero");
                scroll.scrollTo(0,target);
                anchor=firstVisible();
                require(anchor!=null,"visible anchor");
                offset=top(anchor);
                drawCount=0;
                watching=true;
                report.putInt("prefetchY"+p,scroll.getScrollY());
                capture("before"+p);
            });
            waitFor(true);
            SystemClock.sleep(250);
            ui(() -> {
                watching=false;
                require(anchor.getVisibility()==View.VISIBLE && firstVisible()==anchor,"visible anchor identity");
                report.putInt("driftPx"+p,top(anchor)-offset);
                report.putInt("maxFrameDriftPx",worst);
                report.putInt("beforeCorrectionPx",beforeCorrection);
                report.putInt("drawnFrames"+p,drawCount);
                report.putInt("rowCount"+p,cards.size());
                capture("after"+p);
                require(drawCount>0 && top(anchor)==offset && worst<=1,"anchor drift");
            });
        }
        final ViewGroup[] selectedGroup={null};
        final ArrayList<ViewGroup> selectedChildren=new ArrayList<>();
        final int[] groupTop={0};
        final boolean[] groupMid={false};
        ui(() -> {
            require(!groups.isEmpty(),"tool groups required");
            int grouped=0;
            for(Long id:groups.keySet()) {
                ViewGroup group=groups.get(id);
                ArrayList<ViewGroup> children=groupChildren(group);
                require(children.size()>1,"group has multiple tools");
                require(cards.get(id)==children.get(0),"group stable first-tool id");
                String caption=((TextView)group.getChildAt(0)).getText().toString();
                require(caption.matches("(?s).*\\b"+children.size()+"\\b.*"),"group count caption");
                boolean expandable=false;
                for(ViewGroup child:children) {
                    require(child.getVisibility()==View.GONE,"group default collapsed");
                    require(child.getParent()==messages,"group children direct siblings");
                    if(toggle(child).getVisibility()==View.VISIBLE)expandable=true;
                }
                grouped+=children.size();
                if(selectedGroup[0]==null && expandable){selectedGroup[0]=group;selectedChildren.addAll(children);}
            }
            // Every hidden raw tool must belong to one of these exact groups;
            // peer and direct messages must never disappear with group folding.
            int hiddenTools=0;
            for(Long id:cards.keySet()) {
                JSONObject row=rows.get(id);
                ViewGroup card=cards.get(id);
                if(row.has("communication") || row.optString("tool").isEmpty())
                    require(card.getVisibility()==View.VISIBLE,"peer/direct outside tool groups");
                else if(card.getVisibility()==View.GONE)hiddenTools++;
            }
            require(hiddenTools==grouped,"group child coverage/no duplicated tools");
            report.putInt("toolGroups",groups.size());report.putInt("groupedTools",grouped);
            require(selectedGroup[0]!=null,"group expandable detail required");
            ViewGroup group=selectedGroup[0];
            scroll.scrollTo(0,messages.getTop()+group.getTop());groupTop[0]=top(group);
            groupToggle(group).getViewTreeObserver().addOnPreDrawListener(() -> {
                float angle=groupToggle(group).getRotation();
                if(angle>0f && angle<90f)groupMid[0]=true;
                return true;
            });
            require(groupToggle(group).performClick(),"open tool group");
        });
        SystemClock.sleep(370);
        ui(() -> {
            require(top(selectedGroup[0])==groupTop[0],"group opening scroll anchor");
            for(ViewGroup child:selectedChildren)require(child.getVisibility()==View.VISIBLE,"open group child visible");
            require(groupMid[0],"group animation intermediate frame");
            report.putBoolean("groupIntermediateFrame",groupMid[0]);capture("group");
            require(groupToggle(selectedGroup[0]).performClick(),"close tool group");
        });
        SystemClock.sleep(70);
        ui(() -> require(groupToggle(selectedGroup[0]).performClick(),"reverse tool group"));
        SystemClock.sleep(370);
        ui(() -> {
            for(ViewGroup child:selectedChildren)require(child.getVisibility()==View.VISIBLE,"group reverse settled open");
            require(top(selectedGroup[0])==groupTop[0],"group reversal scroll anchor");
            report.putBoolean("groupReverse",true);
        });
        final ViewGroup[] expandable={null};
        boolean[] mid={false};
        ui(() -> {
            int direct=0, action=0, hidden=0,peer=0,metrics=0;
            for(Long id:cards.keySet()) {
                JSONObject row=rows.get(id);
                ViewGroup card=cards.get(id);
                boolean fold=toggle(card).getVisibility()==View.VISIBLE;
                if(!row.optString("tool").isEmpty()) {
                    ViewGroup heading=(ViewGroup)card.getChildAt(0);
                    ViewGroup caption=(ViewGroup)heading.getChildAt(0);
                    TextView facts=(TextView)caption.getChildAt(1);
                    String label=facts.getText().toString();
                    if(!label.isEmpty()) {
                        require(facts.getVisibility()==View.VISIBLE,"action status visible");
                        require(!label.contains(" ms"),"duration unit must stay attached");
                        require(!label.equals("Đang chạy · 0\u00a0ms"),"unknown running time");
                        metrics++;
                    }
                }
                if(row.has("communication")) {peer++;continue;}
                if(row.optString("tool").isEmpty()) {
                    direct++;require(!fold,"unexpected direct fold");
                } else if(row.optString("summary").isEmpty()) {
                    hidden++;require(!fold,"empty detail fold");
                } else {
                    action++;require(fold,"action detail control");
                    if(expandable[0]==null && selectedChildren.contains(card) && card.getVisibility()==View.VISIBLE
                            && card.getChildAt(1).getVisibility()==View.GONE)expandable[0]=card;
                }
            }
            report.putInt("direct",direct);report.putInt("actions",action);
            report.putInt("noDetail",hidden);report.putInt("peer",peer);
            report.putInt("factCaptions",metrics);
            require(metrics>0,"action status captions");
            require(expandable[0]!=null,"action required");
            ViewGroup card=expandable[0];
            scroll.scrollTo(0,messages.getTop()+card.getTop());
            require("Mở chi tiết".contentEquals(toggle(card).getContentDescription()),"expand semantics");
            toggle(card).getViewTreeObserver().addOnPreDrawListener(() -> {
                float angle=toggle(card).getRotation();
                if(angle>0f && angle<90f && card.getChildAt(1).getHeight()>0) mid[0]=true;
                return true;
            });
            require(toggle(card).performClick(),"expand");
        });
        SystemClock.sleep(370);
        ui(() -> {
            ViewGroup card=expandable[0];
            require(card.getChildAt(1).isShown() && card.getChildAt(1).getHeight()>0,"detail visibility");
            report.putBoolean("intermediateFrame",mid[0]);
            require("Thu gọn chi tiết".contentEquals(toggle(card).getContentDescription()),"collapse semantics");
            capture("expanded");
            require(toggle(card).performClick(),"collapse");
        });
        SystemClock.sleep(70);
        ui(() -> require(toggle(expandable[0]).performClick(),"reverse"));
        SystemClock.sleep(330);
        ui(() -> {
            require(expandable[0].getChildAt(1).isShown(),"reverse settled");
            require(toggle(expandable[0]).performClick(),"close again");
        });
        SystemClock.sleep(370);
        ui(() -> require(expandable[0].getChildAt(1).getVisibility()==View.GONE,"collapsed"));
        ui(() -> {
            scroll.scrollTo(0,messages.getTop()+selectedGroup[0].getTop());
            require(groupToggle(selectedGroup[0]).performClick(),"final group collapse");
        });
        SystemClock.sleep(370);
        ui(() -> {
            for(ViewGroup child:selectedChildren)require(child.getVisibility()==View.GONE,"final group children hidden");
            for(Long id:cards.keySet())if(rows.get(id).has("communication") || rows.get(id).optString("tool").isEmpty())
                require(cards.get(id).getVisibility()==View.VISIBLE,"peer/direct survives group collapse");
        });
    }
    @Override public void onStart() {
        try { exercise(); report.putString("result","PASS"); }
        catch(Throwable failure) {
            report.putString("result","FAIL");
            report.putString("failure",failure instanceof AssertionError ? failure.getMessage() : failure.getClass().getSimpleName());
        } finally {
            if(activity!=null)runOnMainSync(() -> activity.finish());
            finish("PASS".equals(report.getString("result"))?Activity.RESULT_OK:Activity.RESULT_CANCELED,report);
        }
    }
}
