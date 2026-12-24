package com.riseon.cockdex;

/** Narrow JNI bridge shared by embedded native conversation surfaces.
 * Native implementation must allowlist history/state/send/receipt and preserve
 * the existing exact-thread ledger. A mutation is never retried by this class. */
public final class NativeBubbleBridge {
    private static final java.util.concurrent.CopyOnWriteArrayList<java.lang.ref.WeakReference<NativeBubbleChatActivity>> AVATAR_VIEWS = new java.util.concurrent.CopyOnWriteArrayList<>();
    private NativeBubbleBridge() { }
    public static native String request(String secret, String requestJson);
    public static native String avatar(String session, String title);

    /** Use Rust's shared identity mapping; never derive a competing palette. */
    public static android.graphics.drawable.Icon avatarIcon(android.content.Context context, String session, String title) {
        android.graphics.Bitmap custom = customAvatar(context,session);
        if(custom!=null)return android.graphics.drawable.Icon.createWithBitmap(custom);
        try {
            System.loadLibrary("claudex_native_ui");
            String raw = avatar(session, title);
            if (raw == null || raw.length() > 1024) throw new IllegalArgumentException();
            org.json.JSONObject spec = new org.json.JSONObject(raw);
            String text = spec.optString("text"), color = spec.optString("color");
            if (text.codePointCount(0,text.length()) < 1 || text.codePointCount(0,text.length()) > 2
                    || !color.matches("#[a-fA-F0-9]{6}") || text.indexOf('\0') >= 0) throw new IllegalArgumentException();
            int edge = 192;
            android.graphics.Bitmap bitmap = android.graphics.Bitmap.createBitmap(edge,edge,android.graphics.Bitmap.Config.ARGB_8888);
            android.graphics.Canvas canvas = new android.graphics.Canvas(bitmap);
            android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
            android.graphics.Path clip = new android.graphics.Path();
            clip.addCircle(edge*.5f,edge*.5f,edge*.5f,android.graphics.Path.Direction.CW);
            canvas.save();canvas.clipPath(clip);
            canvas.drawColor(android.graphics.Color.parseColor(color));
            paint.setColor(0x30ffffff);paint.setStyle(android.graphics.Paint.Style.STROKE);paint.setStrokeWidth(.045f*edge);
            boolean flip=spec.optBoolean("flip");float x=(flip?.08f:.92f)*edge,y=(flip?.92f:.08f)*edge;
            canvas.drawCircle(x,y,.40f*edge,paint);canvas.drawCircle(x,y,.54f*edge,paint);
            paint.setStyle(android.graphics.Paint.Style.FILL);paint.setColor(0xfffff5e9);
            paint.setTypeface(android.graphics.Typeface.create("sans-serif",android.graphics.Typeface.BOLD));
            paint.setTextSize(.39f*edge);paint.setTextAlign(android.graphics.Paint.Align.CENTER);
            android.graphics.Paint.FontMetrics font=paint.getFontMetrics();
            canvas.drawText(text,edge*.5f,edge*.5f-(font.ascent+font.descent)*.5f,paint);
            canvas.restore();
            return android.graphics.drawable.Icon.createWithBitmap(bitmap);
        } catch (Exception | LinkageError unavailable) {
            return android.graphics.drawable.Icon.createWithResource(context,context.getApplicationInfo().icon);
        }
    }

    /** Hash the exact UTF-8 thread id. No caller-controlled filesystem path. */
    static String avatarFileName(String session) throws java.security.NoSuchAlgorithmException {
        if(NativeBubbleChatActivity.canonicalSession(session)==null)throw new IllegalArgumentException();
        byte[] bytes=java.security.MessageDigest.getInstance("SHA-256").digest(session.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        char[] hex="0123456789abcdef".toCharArray();StringBuilder name=new StringBuilder(68);
        for(byte value:bytes){name.append(hex[(value&255)>>>4]);name.append(hex[value&15]);}
        return name.append(".png").toString();
    }

    private static android.graphics.Bitmap customAvatar(android.content.Context context,String session) {
        android.graphics.Bitmap decoded=null;
        try {
            java.io.File files=context.getFilesDir().getCanonicalFile();
            java.io.File folder=new java.io.File(files,"avatars-v1");
            if(!folder.getCanonicalFile().equals(folder))return null;
            java.io.File path=new java.io.File(folder,avatarFileName(session));
            if(!path.getCanonicalFile().equals(path)||!path.isFile()||path.length()<8||path.length()>1048576)return null;
            try(java.io.FileInputStream input=new java.io.FileInputStream(path)) {
                byte[] signature=new byte[8];
                if(input.read(signature)!=8||!java.util.Arrays.equals(signature,new byte[]{(byte)137,80,78,71,13,10,26,10}))return null;
            }
            android.graphics.BitmapFactory.Options bounds=new android.graphics.BitmapFactory.Options();bounds.inJustDecodeBounds=true;
            android.graphics.BitmapFactory.decodeFile(path.getPath(),bounds);
            if(bounds.outWidth!=192||bounds.outHeight!=192||!"image/png".equals(bounds.outMimeType))return null;
            android.graphics.BitmapFactory.Options options=new android.graphics.BitmapFactory.Options();options.inPreferredConfig=android.graphics.Bitmap.Config.ARGB_8888;
            decoded=android.graphics.BitmapFactory.decodeFile(path.getPath(),options);
            if(decoded==null||decoded.getWidth()!=192||decoded.getHeight()!=192)return null;
            android.graphics.Bitmap bitmap=android.graphics.Bitmap.createBitmap(192,192,android.graphics.Bitmap.Config.ARGB_8888);
            android.graphics.Canvas canvas=new android.graphics.Canvas(bitmap);android.graphics.Path circle=new android.graphics.Path();
            circle.addCircle(96,96,96,android.graphics.Path.Direction.CW);canvas.clipPath(circle);
            canvas.drawBitmap(decoded,0,0,new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG|android.graphics.Paint.FILTER_BITMAP_FLAG));
            return bitmap;
        } catch(Exception unavailable) { return null; }
        finally {if(decoded!=null)decoded.recycle();}
    }

    static void observeAvatar(NativeBubbleChatActivity activity) {
        forgetAvatar(activity);AVATAR_VIEWS.add(new java.lang.ref.WeakReference<>(activity));
    }

    static void forgetAvatar(NativeBubbleChatActivity activity) {
        for(java.lang.ref.WeakReference<NativeBubbleChatActivity> ref:AVATAR_VIEWS)
            if(ref.get()==null||ref.get()==activity)AVATAR_VIEWS.remove(ref);
    }

    /** Refresh existing conversation metadata only. Never posts a notification,
     * creates a shortcut, changes its intent, or opens/activates any activity. */
    public static void refreshAvatar(android.content.Context context,String id) {
        final String canonical=NativeBubbleChatActivity.canonicalSession(id);
        if(context==null||canonical==null)return;
        final android.content.Context application=context.getApplicationContext();
        new android.os.Handler(android.os.Looper.getMainLooper()).post(() -> {
            if(application instanceof ClaudexApplication && android.os.Build.VERSION.SDK_INT>=30) {
                ClaudexApplication app=(ClaudexApplication)application;
                android.content.pm.ShortcutManager manager=application.getSystemService(android.content.pm.ShortcutManager.class);
                if(manager!=null)try {
                    String shortcutId="cockdex-chat-"+canonical;
                    java.util.ArrayList<android.content.pm.ShortcutInfo> changes=new java.util.ArrayList<>();
                    for(android.content.pm.ShortcutInfo old:manager.getShortcuts(android.content.pm.ShortcutManager.FLAG_MATCH_DYNAMIC|android.content.pm.ShortcutManager.FLAG_MATCH_PINNED|android.content.pm.ShortcutManager.FLAG_MATCH_CACHED)) {
                        if(!shortcutId.equals(old.getId()))continue;
                        android.content.Intent intent=old.getIntent();
                        if(intent==null||!canonical.equals(NativeBubbleChatActivity.canonicalSession(intent.getStringExtra("bubbleSession")))||!app.acceptsNoticeOwner(intent.getStringExtra("noticeOwner")))continue;
                        String title=old.getShortLabel()==null?"Claudex":old.getShortLabel().toString();
                        android.graphics.drawable.Icon icon=avatarIcon(application,id,title);
                        // ShortcutInfo has no public getPersons(). Our owned
                        // conversation shortcut uses this same title/key.
                        android.app.Person[] people={new android.app.Person.Builder().setName(title).setKey(shortcutId).setIcon(icon).build()};
                        changes.add(new android.content.pm.ShortcutInfo.Builder(application,shortcutId).setIcon(icon).setPersons(people).build());
                        break;
                    }
                    if(!changes.isEmpty())manager.updateShortcuts(changes);
                }catch(RuntimeException unsupported){ /* Existing shortcuts remain intact. */ }
            }
            for(java.lang.ref.WeakReference<NativeBubbleChatActivity> ref:AVATAR_VIEWS) {
                NativeBubbleChatActivity activity=ref.get();
                if(activity==null)AVATAR_VIEWS.remove(ref);else activity.refreshAvatarView(canonical);
            }
        });
    }
}
