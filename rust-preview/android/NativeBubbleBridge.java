package com.riseon.cockdex;

/** Calls into the native library that need no window. */
public final class NativeBubbleBridge {
    private NativeBubbleBridge() { }
    public static native String request(String secret, String requestJson);
    /** Any request of a bubble, over the app's connection. See BubbleGate. */
    static native String peer(String secret, String requestJson);
    /** A bubble is on screen again. */
    static native void shown();
    public static native String avatar(String session, String title);

    /** Bubble/launcher shortcut icons are adaptive; Android owns their mask. */
    public static android.graphics.drawable.Icon avatarIcon(android.content.Context context, String session, String title) {
        return android.graphics.drawable.Icon.createWithAdaptiveBitmap(avatarBitmap(context, session, title, true));
    }

    /** Notification Person icons are ordinary square bitmaps. An adaptive icon
     * here is padded/masked again by some OEM notification layouts (ColorOS). */
    public static android.graphics.drawable.Icon notificationAvatarIcon(android.content.Context context, String session, String title) {
        return android.graphics.drawable.Icon.createWithBitmap(avatarBitmap(context, session, title, false));
    }

    /** Fill the destination edge to edge. No circular clip, black backing tile
     * or adaptive safe-zone padding is baked into a user's photograph. */
    static android.graphics.Bitmap fullBleedAvatar(android.graphics.Bitmap source, int edge) {
        android.graphics.Bitmap bitmap = android.graphics.Bitmap.createBitmap(edge, edge, android.graphics.Bitmap.Config.ARGB_8888);
        android.graphics.Canvas canvas = new android.graphics.Canvas(bitmap);
        canvas.drawBitmap(source, null, new android.graphics.Rect(0, 0, edge, edge),
                new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG | android.graphics.Paint.FILTER_BITMAP_FLAG));
        return bitmap;
    }

    /** Compensate only the adaptive foreground's 108/72 viewport expansion.
     * Extend edge pixels into the overscan, without a backing tile, circular
     * clip or a second scaled copy of the photograph behind the visible one. */
    static android.graphics.Bitmap adaptiveAvatar(android.graphics.Bitmap source, int edge) {
        android.graphics.Bitmap bitmap = android.graphics.Bitmap.createBitmap(edge, edge, android.graphics.Bitmap.Config.ARGB_8888);
        android.graphics.Canvas canvas = new android.graphics.Canvas(bitmap);
        float[] geometry = ConversationBrand.contentGeometry(edge, true);
        float inset = geometry[0], content = geometry[1];
        android.graphics.BitmapShader image = new android.graphics.BitmapShader(source,
                android.graphics.Shader.TileMode.CLAMP, android.graphics.Shader.TileMode.CLAMP);
        android.graphics.Matrix transform = new android.graphics.Matrix();
        transform.setScale(content / source.getWidth(), content / source.getHeight());
        transform.postTranslate(inset, inset);
        image.setLocalMatrix(transform);
        android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG | android.graphics.Paint.FILTER_BITMAP_FLAG);
        paint.setShader(image);
        canvas.drawRect(0, 0, edge, edge, paint);
        return bitmap;
    }

    /** Use Rust's shared identity mapping; never derive a competing palette. */
    private static android.graphics.Bitmap avatarBitmap(android.content.Context context, String session, String title, boolean adaptive) {
        org.json.JSONObject spec = null;
        try {
            System.loadLibrary("claudex_native_ui");
            String raw = avatar(session, title);
            if (raw != null && raw.length() <= 1024) spec = new org.json.JSONObject(raw);
            if (spec != null && spec.has("app_owner") && context.getApplicationContext() instanceof ClaudexApplication) {
                ClaudexApplication app = (ClaudexApplication)context.getApplicationContext();
                // JNI's owner map is process-local and empty after cold start,
                // in a bubble process or when this old/closed chat is absent
                // from the current inventory. Empty here is not a revocation.
                ConversationBrand.rememberRendered(app, app.nativePeerOwner(), session, spec.optString("app_owner"));
            }
        } catch (Exception | LinkageError unavailable) { /* Use the authenticated cached owner. */ }
        String brand = ConversationBrand.of(context, session);
        int edge = adaptive ? 288 : 192;
        android.graphics.Bitmap custom = customAvatar(context,session);
        if (custom != null) {
            try {
                android.graphics.Bitmap filled = adaptive ? adaptiveAvatar(custom, edge) : fullBleedAvatar(custom, edge);
                ConversationBrand.paint(context, filled, brand, adaptive);
                return filled;
            } finally { custom.recycle(); }
        }
        android.graphics.Bitmap bitmap = android.graphics.Bitmap.createBitmap(edge, edge, android.graphics.Bitmap.Config.ARGB_8888);
        android.graphics.Canvas canvas = new android.graphics.Canvas(bitmap);
        try {
            if (spec == null) throw new IllegalArgumentException();
            String text = spec.optString("text"), color = spec.optString("color");
            if (text.codePointCount(0,text.length()) < 1 || text.codePointCount(0,text.length()) > 2
                    || !color.matches("#[a-fA-F0-9]{6}") || text.indexOf('\0') >= 0) throw new IllegalArgumentException();
            android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
            // The gradient fills the entire square. Only the text/rings use the
            // central adaptive safe zone; no rounded corners are pre-rendered.
            int tint=android.graphics.Color.parseColor(color),r=android.graphics.Color.red(tint),g=android.graphics.Color.green(tint),b=android.graphics.Color.blue(tint);
            int top=android.graphics.Color.rgb(Math.min(255,(int)(r*1.28f)),Math.min(255,(int)(g*1.28f)),Math.min(255,(int)(b*1.28f)));
            int low=android.graphics.Color.rgb((int)(r/2.4f),(int)(g/2.4f),(int)(b/2.4f));
            paint.setShader(new android.graphics.RadialGradient(edge*.5f,edge*.26f,edge*.78f,top,low,android.graphics.Shader.TileMode.CLAMP));
            canvas.drawPaint(paint);paint.setShader(null);
            float[] geometry = ConversationBrand.contentGeometry(edge, adaptive);
            float inset = geometry[0], content = geometry[1];
            canvas.save();canvas.translate(inset,inset);
            paint.setColor(0x1cffffff);paint.setStyle(android.graphics.Paint.Style.STROKE);paint.setStrokeWidth(.04f*content);
            boolean flip=spec.optBoolean("flip");float x=(flip?.08f:.92f)*content,y=(flip?.92f:.08f)*content;
            canvas.drawCircle(x,y,.40f*content,paint);canvas.drawCircle(x,y,.54f*content,paint);
            paint.setStyle(android.graphics.Paint.Style.FILL);paint.setColor(0xffffffff);
            paint.setTypeface(android.graphics.Typeface.create("sans-serif",android.graphics.Typeface.BOLD));
            paint.setTextSize(.37f*content);paint.setTextAlign(android.graphics.Paint.Align.CENTER);
            android.graphics.Paint.FontMetrics font=paint.getFontMetrics();
            canvas.drawText(text,content*.5f,content*.5f-(font.ascent+font.descent)*.5f,paint);
            canvas.restore();
        } catch (Exception | LinkageError unavailable) {
            // Last-resort app glyph, still a square full-bleed image. Do not
            // turn the photograph into a black circle when JNI is unavailable.
            canvas.drawColor(0xff262422);
            try {
                android.graphics.drawable.Drawable app = context.getDrawable(context.getApplicationInfo().icon);
                if (app != null) { app.setBounds(0,0,edge,edge); app.draw(canvas); }
            } catch (RuntimeException ignored) { /* Keep the known background and owner below. */ }
        }
        ConversationBrand.paint(context, bitmap, brand, adaptive);
        return bitmap;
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
            // The host stores an uncropped 192x192 square. Leave all source
            // pixels intact; the OS applies its own mask for each surface.
            android.graphics.Bitmap result = decoded;
            decoded = null;
            return result;
        } catch(Exception unavailable) { return null; }
        finally {if(decoded!=null)decoded.recycle();}
    }

    /** Refresh existing conversation metadata in place. Never creates a
     * shortcut, changes its intent, opens a window or emits a new alert. */
    public static void refreshAvatar(android.content.Context context,String id) {
        final String canonical=ClaudexApplication.canonicalSession(id);
        if(context==null||canonical==null)return;
        final android.content.Context application=context.getApplicationContext();
        new android.os.Handler(android.os.Looper.getMainLooper()).post(() -> {
            if(application instanceof ClaudexApplication && android.os.Build.VERSION.SDK_INT<30) {
                try { refreshNotices((ClaudexApplication)application, canonical); }
                catch(RuntimeException unavailable) { /* Retain existing notice. */ }
            }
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
                        android.app.Person[] people={new android.app.Person.Builder().setName(title).setKey(shortcutId).setIcon(notificationAvatarIcon(application,id,title)).build()};
                        changes.add(new android.content.pm.ShortcutInfo.Builder(application,shortcutId)
                                .setShortLabel(title).setLongLived(true).setIntent(intent).setIcon(icon).setPersons(people).build());
                        break;
                    }
                    if(!changes.isEmpty()) {
                        manager.updateShortcuts(changes);
                    }
                }catch(RuntimeException unsupported){ /* Existing shortcuts remain intact. */ }
                try { refreshNotices(app, canonical); }
                catch(RuntimeException unavailable) { /* Retain existing notice. */ }
            }
        });
    }

    /** Called on ordinary app startup/update; refresh only shortcuts whose
     * original intent still belongs to the currently paired host. */
    public static void refreshAllAvatars(android.content.Context context) {
        if (context == null) return;
        android.content.Context application = context.getApplicationContext();
        if (!(application instanceof ClaudexApplication)) return;
        ClaudexApplication app = (ClaudexApplication)application;
        new android.os.Handler(android.os.Looper.getMainLooper()).post(() -> {
            java.util.HashSet<String> sessions = new java.util.HashSet<>();
            try {
                android.app.NotificationManager notifications = app.getSystemService(android.app.NotificationManager.class);
                if (notifications != null) for (android.service.notification.StatusBarNotification active : notifications.getActiveNotifications()) {
                    String shortcut = active.getNotification().getShortcutId();
                    if (shortcut == null || !shortcut.startsWith("cockdex-chat-")) continue;
                    String id = ClaudexApplication.canonicalSession(shortcut.substring(13));
                    if (id != null) sessions.add(id);
                }
            } catch (RuntimeException unavailable) { /* Shortcuts can still be refreshed independently. */ }
            try {
                if (android.os.Build.VERSION.SDK_INT < 30) return;
                android.content.pm.ShortcutManager manager = app.getSystemService(android.content.pm.ShortcutManager.class);
                if (manager == null) return;
                for (android.content.pm.ShortcutInfo shortcut : manager.getShortcuts(android.content.pm.ShortcutManager.FLAG_MATCH_DYNAMIC
                        | android.content.pm.ShortcutManager.FLAG_MATCH_PINNED | android.content.pm.ShortcutManager.FLAG_MATCH_CACHED)) {
                    android.content.Intent intent = shortcut.getIntent();
                    if (intent == null || !app.acceptsNoticeOwner(intent.getStringExtra("noticeOwner"))) continue;
                    String id = ClaudexApplication.canonicalSession(intent.getStringExtra("bubbleSession"));
                    if (id != null && ("cockdex-chat-" + id).equals(shortcut.getId())) sessions.add(id);
                }
            } catch (RuntimeException unavailable) { /* Active notifications still refresh without a shortcut. */ }
            finally { for (String id : sessions) refreshAvatar(app, id); }
        });
    }

    private static android.app.Notification.MessagingStyle.Message refreshedMessage(
            android.app.Notification.MessagingStyle.Message old, android.graphics.drawable.Icon icon) {
        android.app.Person person = old.getSenderPerson();
        android.app.Notification.MessagingStyle.Message message = new android.app.Notification.MessagingStyle.Message(
                old.getText(), old.getTimestamp(), person == null ? null : person.toBuilder().setIcon(icon).build());
        if (old.getDataMimeType() != null && old.getDataUri() != null) message.setData(old.getDataMimeType(), old.getDataUri());
        message.getExtras().putAll(old.getExtras());
        return message;
    }

    private static void refreshNotices(ClaudexApplication app, String session) {
        android.app.NotificationManager manager = app.getSystemService(android.app.NotificationManager.class);
        if (manager == null) return;
        String shortcut = "cockdex-chat-" + session;
        for (android.service.notification.StatusBarNotification active : manager.getActiveNotifications()) {
            android.app.Notification notice = active.getNotification();
            if (!shortcut.equals(notice.getShortcutId())) continue;
            android.app.Notification.Builder builder = android.app.Notification.Builder.recoverBuilder(app, notice)
                    .setOnlyAlertOnce(true);
            CharSequence title = notice.extras.getCharSequence(android.app.Notification.EXTRA_TITLE, "Claudex");
            android.graphics.drawable.Icon icon = notificationAvatarIcon(app, session, title.toString());
            // recoverBuilder can retain an old adaptive largeIcon separately
            // from MessagingStyle's Person. Replace both paths for OEM layouts.
            builder.setLargeIcon(icon);
            android.app.Notification.Style recovered = builder.getStyle();
            android.app.Notification.MessagingStyle old = recovered instanceof android.app.Notification.MessagingStyle
                    ? (android.app.Notification.MessagingStyle)recovered : null;
            if (old != null && android.os.Build.VERSION.SDK_INT >= 28) {
                android.app.Notification.MessagingStyle style = new android.app.Notification.MessagingStyle(old.getUser())
                        .setConversationTitle(old.getConversationTitle()).setGroupConversation(old.isGroupConversation());
                for (android.app.Notification.MessagingStyle.Message message : old.getHistoricMessages()) style.addHistoricMessage(refreshedMessage(message, icon));
                for (android.app.Notification.MessagingStyle.Message message : old.getMessages()) style.addMessage(refreshedMessage(message, icon));
                builder.setStyle(style);
            }
            builder.setSmallIcon(app.chatNotificationIcon(session));
            manager.notify(active.getTag(), active.getId(), builder.build());
        }
    }
}
