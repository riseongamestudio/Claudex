package com.riseon.cockdex;

import android.app.Activity;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.media.MediaPlayer;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.VideoView;
import java.io.File;

/** Native-only warm-theme viewer for private draft videos. No WebView/HTML. */
public final class NativeMediaActivity extends Activity {
    public static final String EXTRA_PATH = "cockdex.media.path";
    private static final int WARM_BACKGROUND = Color.rgb(27, 23, 20);
    private static final int WARM_SURFACE = Color.rgb(58, 48, 40);
    private static final int WARM_ACCENT = Color.rgb(247, 174, 102);
    private static final int WARM_TEXT = Color.rgb(250, 240, 228);

    private final Handler handler = new Handler(Looper.getMainLooper());
    private VideoView video;
    private SeekBar seek;
    private TextView position;
    private Button playPause;
    private boolean seeking;
    private boolean fullscreen;

    private int dp(float value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private GradientDrawable rounded(int color, float radius) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setColor(color);
        drawable.setCornerRadius(dp(radius));
        return drawable;
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        requestWindowFeature(Window.FEATURE_NO_TITLE);
        getWindow().setStatusBarColor(WARM_BACKGROUND);
        getWindow().setNavigationBarColor(WARM_BACKGROUND);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        buildUi();
        String path = getIntent().getStringExtra(EXTRA_PATH);
        ClaudexApplication app = (ClaudexApplication) getApplication();
        if (path == null || !app.isInternalMediaPath(path)) {
            showError("Tệp video không còn khả dụng.");
            return;
        }
        video.setVideoURI(Uri.fromFile(new File(path)));
        video.setOnPreparedListener(new MediaPlayer.OnPreparedListener() {
            @Override public void onPrepared(MediaPlayer player) {
                seek.setMax(Math.max(1, video.getDuration()));
                updatePosition();
                video.start();
                playPause.setText("Tạm dừng");
                updatePosition();
            }
        });
        video.setOnCompletionListener(new MediaPlayer.OnCompletionListener() {
            @Override public void onCompletion(MediaPlayer player) {
                playPause.setText("Phát lại");
                updatePosition();
            }
        });
        video.setOnErrorListener(new MediaPlayer.OnErrorListener() {
            @Override public boolean onError(MediaPlayer mp, int what, int extra) {
                showError("Không phát được video.");
                return true;
            }
        });
    }

    private void buildUi() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setPadding(dp(16), dp(12), dp(16), dp(12));
        root.setBackgroundColor(WARM_BACKGROUND);

        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView title = new TextView(this);
        title.setText("Video");
        title.setTextColor(WARM_TEXT);
        title.setTextSize(17);
        title.setGravity(Gravity.CENTER_VERTICAL);
        title.setTypeface(null, android.graphics.Typeface.BOLD);
        header.addView(title, new LinearLayout.LayoutParams(0, dp(48), 1f));
        Button close = button("Đóng", WARM_SURFACE, WARM_TEXT);
        close.setOnClickListener(v -> finish());
        header.addView(close, new LinearLayout.LayoutParams(dp(76), dp(44)));
        root.addView(header, new LinearLayout.LayoutParams(-1, dp(52)));

        FrameLayout mediaFrame = new FrameLayout(this);
        mediaFrame.setBackgroundColor(Color.BLACK);
        video = new VideoView(this);
        mediaFrame.addView(video, new FrameLayout.LayoutParams(-1, -1));
        root.addView(mediaFrame, new LinearLayout.LayoutParams(-1, 0, 1f));

        position = new TextView(this);
        position.setTextColor(WARM_TEXT);
        position.setTextSize(13);
        position.setGravity(Gravity.CENTER);
        root.addView(position, new LinearLayout.LayoutParams(-1, dp(28)));

        seek = new SeekBar(this);
        seek.setMax(1);
        seek.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar bar, int value, boolean fromUser) {
                if (fromUser) position.setText(formatTime(value) + " / " + formatTime(seek.getMax()));
            }
            @Override public void onStartTrackingTouch(SeekBar bar) { seeking = true; }
            @Override public void onStopTrackingTouch(SeekBar bar) { seeking = false; video.seekTo(bar.getProgress()); updatePosition(); }
        });
        root.addView(seek, new LinearLayout.LayoutParams(-1, dp(44)));

        LinearLayout controls = new LinearLayout(this);
        controls.setGravity(Gravity.CENTER_VERTICAL);
        playPause = button("Phát", WARM_ACCENT, WARM_BACKGROUND);
        playPause.setOnClickListener(v -> {
            if (video.isPlaying()) { video.pause(); playPause.setText("Phát"); updatePosition(); }
            else { video.start(); playPause.setText("Tạm dừng"); updatePosition(); }
        });
        controls.addView(playPause, new LinearLayout.LayoutParams(0, dp(46), 1f));
        Button full = button("Toàn màn hình", WARM_SURFACE, WARM_TEXT);
        full.setOnClickListener(v -> setFullscreen(!fullscreen));
        LinearLayout.LayoutParams fullParams = new LinearLayout.LayoutParams(0, dp(46), 1f);
        fullParams.leftMargin = dp(8);
        controls.addView(full, fullParams);
        root.addView(controls, new LinearLayout.LayoutParams(-1, dp(54)));

        root.setOnApplyWindowInsetsListener((v, insets) -> {
            v.setPadding(dp(16) + insets.getSystemWindowInsetLeft(), dp(8) + insets.getSystemWindowInsetTop(),
                         dp(16) + insets.getSystemWindowInsetRight(), dp(8) + insets.getSystemWindowInsetBottom());
            return insets;
        });
        setContentView(root);
    }

    private Button button(String text, int background, int foreground) {
        Button button = new Button(this);
        button.setText(text);
        button.setTextColor(foreground);
        button.setTextSize(14);
        button.setAllCaps(false);
        button.setMinHeight(0);
        button.setMinWidth(0);
        button.setPadding(dp(8), 0, dp(8), 0);
        button.setBackground(rounded(background, 14));
        return button;
    }

    private void showError(String message) {
        if (video != null) video.setVisibility(View.GONE);
        if (position != null) { position.setText(message); position.setTextColor(WARM_ACCENT); }
    }

    private void updatePosition() {
        if (video == null || seek == null || position == null) return;
        int current = Math.max(0, video.getCurrentPosition());
        int duration = Math.max(1, video.getDuration());
        if (!seeking) seek.setProgress(Math.min(current, duration));
        position.setText(formatTime(current) + " / " + formatTime(duration));
        handler.removeCallbacks(positionTick);
        if (video.isPlaying()) handler.postDelayed(positionTick, 200L);
    }

    private final Runnable positionTick = new Runnable() {
        @Override public void run() { updatePosition(); }
    };

    private String formatTime(int milliseconds) {
        int seconds = Math.max(0, milliseconds / 1000);
        return String.format(java.util.Locale.ROOT, "%d:%02d", seconds / 60, seconds % 60);
    }

    private void setFullscreen(boolean value) {
        fullscreen = value;
        int flags = View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION |
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN |
                View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_LAYOUT_STABLE;
        getWindow().getDecorView().setSystemUiVisibility(value ? flags : View.SYSTEM_UI_FLAG_LAYOUT_STABLE);
        getWindow().setFlags(value ? WindowManager.LayoutParams.FLAG_FULLSCREEN : 0,
                WindowManager.LayoutParams.FLAG_FULLSCREEN);
    }

    @Override public void onBackPressed() {
        if (fullscreen) { setFullscreen(false); return; }
        super.onBackPressed();
    }

    @Override protected void onPause() {
        if (video != null && video.isPlaying()) video.pause();
        super.onPause();
    }

    @Override protected void onDestroy() {
        handler.removeCallbacksAndMessages(null);
        if (video != null) video.stopPlayback();
        super.onDestroy();
    }
}
