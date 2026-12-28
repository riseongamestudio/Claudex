package com.riseon.cockdex;

/** Conversation owner supplied by the authenticated host, never a title guess.
 * `owner` elsewhere is the paired-host digest, not Claude/Codex identity. */
final class ConversationBrand {
    private static final String STORE = "native-claudex-conversation-brand-v1";
    private ConversationBrand() { }

    static String valid(String value) {
        return "claude".equals(value) || "codex".equals(value) ? value : "";
    }

    static boolean remember(ClaudexApplication app, String host, String session, String value) {
        String id = ClaudexApplication.canonicalSession(session), brand = valid(value);
        if (id == null || !app.acceptsNoticeOwner(host)) return false;
        android.content.SharedPreferences store = app.getSharedPreferences(STORE, android.content.Context.MODE_PRIVATE);
        boolean sameHost = host.equals(store.getString("host", ""));
        String old = sameHost ? store.getString(id, "") : "";
        if (sameHost && old.equals(brand)) return false;
        android.content.SharedPreferences.Editor edit = store.edit();
        if (!sameHost) edit.clear().putString("host", host);
        // An explicitly unknown host value clears the old mark. It must never
        // retain another provider's icon when a session changes ownership.
        if (brand.isEmpty()) edit.remove(id); else edit.putString(id, brand);
        edit.apply();
        return !old.equals(brand);
    }

    static String of(android.content.Context context, String session) {
        String id = ClaudexApplication.canonicalSession(session);
        if (id == null || !(context.getApplicationContext() instanceof ClaudexApplication)) return "";
        ClaudexApplication app = (ClaudexApplication)context.getApplicationContext();
        android.content.SharedPreferences store = app.getSharedPreferences(STORE, android.content.Context.MODE_PRIVATE);
        return app.acceptsNoticeOwner(store.getString("host", "")) ? valid(store.getString(id, "")) : "";
    }

    static int smallIcon(android.content.Context context, String session, int fallback) {
        String brand = of(context, session);
        if (brand.isEmpty()) return fallback;
        int icon = context.getResources().getIdentifier("claude".equals(brand) ? "ic_claude" : "ic_codex", "drawable", context.getPackageName());
        return icon == 0 ? fallback : icon;
    }

    static float[] badgeGeometry(float size) {
        return badgeGeometry(size, true);
    }

    static float[] badgeGeometry(float size, boolean adaptive) {
        return adaptive
                ? new float[] {size * (103f / 288f), size * (30f / 288f), size * (19f / 288f)}
                : new float[] {size * (38f / 192f), size * (24f / 192f), size * (15f / 192f)};
    }

    /** Same vector/ink as desktop Head: Claude orange, Codex warm white.
     * Top-left, entirely inside the adaptive icon's central safe circle.
     * Android owns bottom-right for its app badge; never draw over that badge. */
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
        float[] geometry = badgeGeometry(size, adaptive);
        float center = geometry[0], radius = geometry[1];
        android.graphics.Canvas canvas = new android.graphics.Canvas(bitmap);
        android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
        paint.setColor(0xff262422); canvas.drawCircle(center, center, radius, paint);
        paint.setStyle(android.graphics.Paint.Style.STROKE); paint.setStrokeWidth(size / 288f);
        paint.setColor(0x2effffff); canvas.drawCircle(center, center, radius - size / 576f, paint);
        mark.setTint("claude".equals(brand) ? 0xffee8f56 : 0xfff4f2f0);
        float half = geometry[2];
        mark.setBounds(Math.round(center-half), Math.round(center-half), Math.round(center+half), Math.round(center+half));
        mark.draw(canvas);
    }
}
