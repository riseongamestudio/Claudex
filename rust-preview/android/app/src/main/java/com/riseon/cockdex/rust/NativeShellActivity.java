package com.riseon.cockdex.rust;

import android.app.Activity;
import android.graphics.Color;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import org.json.JSONArray;
import org.json.JSONObject;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

public final class NativeShellActivity extends Activity {
  static { System.loadLibrary("claudex_phone"); }
  private static native String nativeShellSnapshot();
  private static native String nativeShellHistory(String pairing, String thread, long before, int limit);
  private final ExecutorService io = Executors.newSingleThreadExecutor();
  private LinearLayout messages;
  private TextView status;
  private EditText pairing;
  private EditText thread;
  private long olderCursor = -1;
  private boolean loading;

  @Override public void onCreate(Bundle state) {
    super.onCreate(state);
    setTitle("Claudex");
    setContentView(buildSurface(getIntent().getStringExtra("thread")));
  }

  private View buildSurface(String requestedThread) {
    LinearLayout root = new LinearLayout(this);
    root.setOrientation(LinearLayout.VERTICAL);
    root.setPadding(px(16), px(12), px(16), px(12));
    root.setBackgroundColor(Color.rgb(250, 247, 242));
    TextView title = text("Claudex", 24, Color.rgb(40, 35, 31));
    title.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
    root.addView(title, new LinearLayout.LayoutParams(-1, px(38)));
    status = text(snapshotStatus(), 14, Color.rgb(82, 72, 64));
    status.setContentDescription("Native connection status");
    root.addView(status, new LinearLayout.LayoutParams(-1, px(32)));

    pairing = field("Mã ghép nối (64 ký tự)", null);
    pairing.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);
    root.addView(pairing, new LinearLayout.LayoutParams(-1, px(52)));
    thread = field("ID phiên", requestedThread);
    root.addView(thread, new LinearLayout.LayoutParams(-1, px(52)));

    LinearLayout actions = new LinearLayout(this);
    actions.setGravity(Gravity.CENTER_VERTICAL);
    Button refresh = button("Tải lịch sử");
    refresh.setContentDescription("Load paired history");
    refresh.setOnClickListener(v -> load(-1, false));
    Button older = button("Cũ hơn");
    older.setContentDescription("Load older history");
    older.setOnClickListener(v -> { if (olderCursor >= 0) load(olderCursor, true); });
    actions.addView(refresh, new LinearLayout.LayoutParams(0, px(48), 1));
    actions.addView(older, new LinearLayout.LayoutParams(0, px(48), 1));
    root.addView(actions, new LinearLayout.LayoutParams(-1, px(56)));

    ScrollView scroll = new ScrollView(this);
    scroll.setFillViewport(true);
    messages = new LinearLayout(this);
    messages.setOrientation(LinearLayout.VERTICAL);
    messages.setPadding(0, px(8), 0, px(18));
    messages.setContentDescription("Native paired message history");
    scroll.addView(messages, new ScrollView.LayoutParams(-1, -2));
    root.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
    TextView hint = text("Lịch sử chỉ đọc · dữ liệu đi qua phiên ghép nối Rust", 12, Color.rgb(105, 94, 84));
    root.addView(hint, new LinearLayout.LayoutParams(-1, px(28)));
    return root;
  }

  private String snapshotStatus() {
    try { return new JSONObject(nativeShellSnapshot()).optString("status", "Sẵn sàng ghép nối"); }
    catch (Exception ignored) { return "Sẵn sàng ghép nối"; }
  }

  private void load(long before, boolean append) {
    if (loading) return;
    String code = pairing.getText().toString().trim();
    String id = thread.getText().toString().trim();
    if (code.length() != 64 || id.isEmpty()) { status.setText("Nhập mã ghép nối 64 ký tự và ID phiên"); return; }
    loading = true; status.setText("Đang đọc lịch sử…");
    io.submit(() -> {
      String raw = nativeShellHistory(code, id, before, 40);
      runOnUiThread(() -> applyHistory(raw, append));
    });
  }

  private void applyHistory(String raw, boolean append) {
    loading = false;
    try {
      JSONObject value = new JSONObject(raw);
      if (value.has("error")) throw new IllegalStateException(value.optString("error"));
      JSONArray rows = value.optJSONArray("messages");
      if (!append) messages.removeAllViews();
      long first = -1;
      if (rows != null) for (int step = 0; step < rows.length(); step++) {
        int i = append ? rows.length() - 1 - step : step;
        JSONObject row = rows.optJSONObject(i); if (row == null) continue;
        long position = row.optLong("pos", -1);
        if (position >= 0 && (first < 0 || position < first)) first = position;
        String who = row.optString("who", "message");
        String at = row.optString("at", "");
        String body = row.optString("text", "");
        TextView card = text(who + (at.isEmpty() ? "" : " · " + at) + "\n" + body, 15, Color.rgb(40, 35, 31));
        card.setContentDescription("Message " + who);
        card.setBackgroundColor(Color.WHITE);
        card.setPadding(px(14), px(10), px(14), px(10));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-1, -2);
        lp.setMargins(0, 0, 0, px(8));
        if (append) messages.addView(card, 0, lp); else messages.addView(card, lp);
      }
      olderCursor = value.optBoolean("more", false) ? first : -1;
      status.setText("Đã tải " + (rows == null ? 0 : rows.length()) + " tin nhắn" + (olderCursor >= 0 ? " · còn trang cũ hơn" : ""));
    } catch (Exception e) { status.setText("Không đọc được lịch sử: " + e.getMessage()); }
  }

  private EditText field(String hint, String value) { EditText e = new EditText(this); e.setHint(hint); e.setSingleLine(true); if (value != null) e.setText(value); e.setTextSize(14); e.setContentDescription(hint); return e; }
  private Button button(String label) { Button b = new Button(this); b.setText(label); b.setAllCaps(false); return b; }
  private TextView text(String value, int size, int color) { TextView t = new TextView(this); t.setText(value); t.setTextSize(size); t.setTextColor(color); return t; }
  private int px(int dp) { return (int)(dp * getResources().getDisplayMetrics().density + .5f); }
  @Override protected void onDestroy() { io.shutdownNow(); super.onDestroy(); }
}

