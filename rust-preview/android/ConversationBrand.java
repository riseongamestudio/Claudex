package com.riseon.cockdex;

/** Conversation owner supplied by the authenticated host, never a title guess.
 * `owner` elsewhere is the paired-host digest, not Claude/Codex identity. */
final class ConversationBrand {
    private static final String STORE = "native-claudex-conversation-brand-v1";
    private static final Object STORE_LOCK = new Object();
    private ConversationBrand() { }

    static String valid(String value) {
        return "claude".equals(value) || "codex".equals(value) ? value : "";
    }

    /** Exact authenticated transport kind, never a title, UUID prefix or substring. */
    static String fromKind(String kind) {
        if ("Claude".equals(kind) || "Claude CLI".equals(kind)) return "claude";
        if ("Desktop".equals(kind) || "CLI".equals(kind) || "Agent".equals(kind)) return "codex";
        return "";
    }

    /** A renderer/process-local miss is not an authoritative owner update. */
    static boolean rememberKnown(ClaudexApplication app, String host, String session, String value) {
        String brand = valid(value);
        return !brand.isEmpty() && remember(app, host, session, brand);
    }

    /** JNI may seed an uncached owner, but cannot overwrite an inventory
     * decision, including an explicitly unknown owner persisted as "". */
    static boolean rememberRendered(ClaudexApplication app, String host, String session, String value) {
        String brand = valid(value);
        if (brand.isEmpty()) return false;
        String id = ClaudexApplication.canonicalSession(session);
        if (id == null || !app.acceptsNoticeOwner(host)) return false;
        synchronized (STORE_LOCK) {
            android.content.SharedPreferences store = app.getSharedPreferences(STORE, android.content.Context.MODE_PRIVATE);
            if (host.equals(store.getString("host", "")) && store.contains(id)) return false;
            return remember(app, host, id, brand);
        }
    }

    static boolean remember(ClaudexApplication app, String host, String session, String value) {
        String id = ClaudexApplication.canonicalSession(session), brand = valid(value);
        if (id == null || !app.acceptsNoticeOwner(host)) return false;
        synchronized (STORE_LOCK) {
            android.content.SharedPreferences store = app.getSharedPreferences(STORE, android.content.Context.MODE_PRIVATE);
            boolean sameHost = host.equals(store.getString("host", ""));
            String old = sameHost ? store.getString(id, "") : "";
            if (sameHost && store.contains(id) && old.equals(brand)) return false;
            android.content.SharedPreferences.Editor edit = store.edit();
            if (!sameHost) edit.clear().putString("host", host);
            // Serialize the host-scoped read/modify/write across feed, push and
            // drawing threads. apply updates the in-process cache immediately.
            // Keep an explicit unknown as a tombstone: a stale per-process JNI
            // map must not revive a provider that the inventory revoked.
            edit.putString(id, brand);
            edit.apply();
            return !old.equals(brand);
        }
    }

    static String of(android.content.Context context, String session) {
        String id = ClaudexApplication.canonicalSession(session);
        if (id == null || !(context.getApplicationContext() instanceof ClaudexApplication)) return "";
        ClaudexApplication app = (ClaudexApplication)context.getApplicationContext();
        synchronized (STORE_LOCK) {
            android.content.SharedPreferences store = app.getSharedPreferences(STORE, android.content.Context.MODE_PRIVATE);
            return app.acceptsNoticeOwner(store.getString("host", "")) ? valid(store.getString(id, "")) : "";
        }
    }

    static int smallIcon(android.content.Context context, String session, int fallback) {
        String brand = of(context, session);
        if (brand.isEmpty()) return fallback;
        int icon = context.getResources().getIdentifier("claude".equals(brand) ? "ic_claude" : "ic_codex", "drawable", context.getPackageName());
        return icon == 0 ? fallback : icon;
    }

    static final class Badge {
        final float x, y, radius, glyph;
        Badge(float x, float y, float radius, float glyph) {
            this.x = x;
            this.y = y;
            this.radius = radius;
            this.glyph = glyph;
        }
    }

    static Badge badgeGeometry(float size, boolean adaptive) {
        // SystemUI mirrors the app badge at the bottom and the unread dot
        // at the top. Keep the provider centered between both possible dots.
        if (adaptive) {
            float unit = size / 288f;
            return new Badge(size / 2f, 84f * unit, 25f * unit, 17f * unit);
        }
        float unit = size / 192f;
        return new Badge(38f * unit, 38f * unit, 24f * unit, 15f * unit);
    }

    /** 108dp adaptive layers show their central 72dp before the OEM mask.
     * An ordinary notification bitmap has no extra viewport or magnification. */
    static float[] contentGeometry(float size, boolean adaptive) {
        float content = adaptive ? size * (72f / 108f) : size;
        return new float[] {(size - content) / 2f, content};
    }

    /** Same vector/ink as desktop Head: Claude orange, Codex warm white. */
    static void paint(android.content.Context context, android.graphics.Bitmap bitmap, String brand) {
        paint(context, bitmap, brand, true);
    }

    static void paint(android.content.Context context, android.graphics.Bitmap bitmap, String brand, boolean adaptive) {
        brand = valid(brand);
        if (brand.isEmpty()) return;
        int resource = context.getResources().getIdentifier("claude".equals(brand) ? "ic_claude" : "ic_codex", "drawable", context.getPackageName());
        if (resource == 0) return;
        android.graphics.drawable.Drawable mark = context.getDrawable(resource);
        if (mark == null) return;
        mark = mark.mutate();
        float size = bitmap.getWidth();
        Badge geometry = badgeGeometry(size, adaptive);
        float center = geometry.x, cy = geometry.y, radius = geometry.radius;
        android.graphics.Canvas canvas = new android.graphics.Canvas(bitmap);
        android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
        paint.setColor(0xff262422); canvas.drawCircle(center, cy, radius, paint);
        paint.setStyle(android.graphics.Paint.Style.STROKE); paint.setStrokeWidth(size / 288f);
        paint.setColor(0x2effffff); canvas.drawCircle(center, cy, radius - size / 576f, paint);
        mark.setTint("claude".equals(brand) ? 0xffee8f56 : 0xfff4f2f0);
        float half = geometry.glyph;
        mark.setBounds(Math.round(center-half), Math.round(cy-half), Math.round(center+half), Math.round(cy+half));
        mark.draw(canvas);
    }
}
