package com.riseon.cockdex;

/** Calls into the native library that need no window. */
public final class NativeBubbleBridge {
    private NativeBubbleBridge() { }
    public static native String request(String secret, String requestJson);
    /** Any request of a bubble, over the app's connection. See BubbleGate. */
    static native String peer(String secret, String requestJson);
    /** A bubble is on screen again; `list` asks it for the list, `chat` for
     * that chat unless it is empty. */
    static native void shown(boolean list, String chat);
    public static native String avatar(String session, String title);

    /** Use Rust's shared identity mapping; never derive a competing palette. */
    public static android.graphics.drawable.Icon avatarIcon(android.content.Context context, String session, String title) {
        android.graphics.Bitmap custom = customAvatar(context,session);
        if(custom!=null) {
            android.graphics.Bitmap filled=bled(custom.getWidth());
            android.graphics.Canvas canvas=new android.graphics.Canvas(filled);
            canvas.drawColor(0xff262422);canvas.drawBitmap(custom,custom.getWidth()*.25f,custom.getHeight()*.25f,null);
            return android.graphics.drawable.Icon.createWithAdaptiveBitmap(filled);
        }
        try {
            System.loadLibrary("claudex_native_ui");
            String raw = avatar(session, title);
            if (raw == null || raw.length() > 1024) throw new IllegalArgumentException();
            org.json.JSONObject spec = new org.json.JSONObject(raw);
            String text = spec.optString("text"), color = spec.optString("color");
            if (text.codePointCount(0,text.length()) < 1 || text.codePointCount(0,text.length()) > 2
                    || !color.matches("#[a-fA-F0-9]{6}") || text.indexOf('\0') >= 0) throw new IllegalArgumentException();
            int edge = 192;
            android.graphics.Bitmap bitmap = bled(edge);
            android.graphics.Canvas canvas = new android.graphics.Canvas(bitmap);
            android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
            canvas.translate(edge*.25f,edge*.25f);
            // As Monogram in controls.slint draws it: lit from above as a ball is.
            int tint=android.graphics.Color.parseColor(color),r=android.graphics.Color.red(tint),g=android.graphics.Color.green(tint),b=android.graphics.Color.blue(tint);
            int top=android.graphics.Color.rgb(Math.min(255,(int)(r*1.28f)),Math.min(255,(int)(g*1.28f)),Math.min(255,(int)(b*1.28f)));
            int low=android.graphics.Color.rgb((int)(r/2.4f),(int)(g/2.4f),(int)(b/2.4f));
            paint.setShader(new android.graphics.RadialGradient(edge*.5f,edge*.26f,edge*.78f,top,low,android.graphics.Shader.TileMode.CLAMP));
            canvas.drawPaint(paint);paint.setShader(null);
            paint.setColor(0x1cffffff);paint.setStyle(android.graphics.Paint.Style.STROKE);paint.setStrokeWidth(.04f*edge);
            boolean flip=spec.optBoolean("flip");float x=(flip?.08f:.92f)*edge,y=(flip?.92f:.08f)*edge;
            canvas.drawCircle(x,y,.40f*edge,paint);canvas.drawCircle(x,y,.54f*edge,paint);
            paint.setStyle(android.graphics.Paint.Style.FILL);paint.setColor(0xffffffff);
            paint.setTypeface(android.graphics.Typeface.create("sans-serif",android.graphics.Typeface.BOLD));
            paint.setTextSize(.37f*edge);paint.setTextAlign(android.graphics.Paint.Align.CENTER);
            android.graphics.Paint.FontMetrics font=paint.getFontMetrics();
            canvas.drawText(text,edge*.5f,edge*.5f-(font.ascent+font.descent)*.5f,paint);
            return android.graphics.drawable.Icon.createWithAdaptiveBitmap(bitmap);
        } catch (Exception | LinkageError unavailable) {
            return android.graphics.drawable.Icon.createWithResource(context,context.getApplicationInfo().icon);
        }
    }

    /** Room for a quarter more on every side, which each phone cuts to its own
     * shape. A round picture alone is set on a white tile by some. */
    private static android.graphics.Bitmap bled(int edge) {
        return android.graphics.Bitmap.createBitmap(edge*3/2,edge*3/2,android.graphics.Bitmap.Config.ARGB_8888);
    }

    /** Hash the exact UTF-8 thread id. No caller-controlled filesystem path. */
    static String avatarFileName(String session) throws java.security.NoSuchAlgorithmException {
        if(ClaudexApplication.canonicalSession(session)==null)throw new IllegalArgumentException();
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

    /** Refresh existing conversation metadata only. Never posts a notification,
     * creates a shortcut, changes its intent, or opens/activates any activity. */
    public static void refreshAvatar(android.content.Context context,String id) {
        final String canonical=ClaudexApplication.canonicalSession(id);
        if(context==null||canonical==null)return;
        final android.content.Context application=context.getApplicationContext();
        if(application instanceof ClaudexApplication)((ClaudexApplication)application).renewHead(canonical);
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
                        if(intent==null||!canonical.equals(ClaudexApplication.canonicalSession(intent.getStringExtra("bubbleSession")))||!app.acceptsNoticeOwner(intent.getStringExtra("noticeOwner")))continue;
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
        });
    }
}
