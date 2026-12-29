package com.riseon.cockdex;

import android.app.Activity;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.TextView;
import androidx.media3.common.AudioAttributes;
import androidx.media3.common.MediaItem;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.ui.AspectRatioFrameLayout;
import androidx.media3.ui.PlayerControlView;
import androidx.media3.ui.PlayerView;
import java.io.File;

/** Local attachments only. Media3 owns playback, scrubbing, replay and controller timing. */
public final class NativeMediaActivity extends Activity {
    public static final String EXTRA_PATH = "cockdex.media.path";
    private PlayerView surface;
    private ExoPlayer player;
    private View header;
    private TextView error;
    private Uri media;
    private long position;
    private boolean play = true;
    private boolean failed;

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        requestWindowFeature(Window.FEATURE_NO_TITLE);
        Window window = getWindow();
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
        } else {
            window.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        surface = new PlayerView(this);
        surface.setResizeMode(AspectRatioFrameLayout.RESIZE_MODE_FIT);
        surface.setShowBuffering(PlayerView.SHOW_BUFFERING_WHEN_PLAYING);
        surface.setShowPreviousButton(false);
        surface.setShowNextButton(false);
        surface.setShowRewindButton(false);
        surface.setShowFastForwardButton(false);
        surface.setControllerShowTimeoutMs(2200);
        root.addView(surface, new FrameLayout.LayoutParams(-1, -1));

        error = new TextView(this);
        error.setTextColor(Color.WHITE);
        error.setTextSize(16);
        error.setGravity(Gravity.CENTER);
        error.setVisibility(View.GONE);
        root.addView(error, new FrameLayout.LayoutParams(-1, -1));

        FrameLayout top = new FrameLayout(this);
        header = top;
        top.setBackground(new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM,
                new int[] {0x99000000, Color.TRANSPARENT}));
        ImageButton close = new ImageButton(this);
        close.setContentDescription("Đóng video");
        close.setImageResource(R.drawable.ic_media_back);
        android.util.TypedValue ripple = new android.util.TypedValue();
        getTheme().resolveAttribute(android.R.attr.selectableItemBackgroundBorderless, ripple, true);
        close.setBackgroundResource(ripple.resourceId);
        close.setOnClickListener(v -> finish());
        top.addView(close, new FrameLayout.LayoutParams(dp(48), dp(48), Gravity.START | Gravity.TOP));
        root.addView(top, new FrameLayout.LayoutParams(-1, -2, Gravity.TOP));

        // Reserve stable space for controls only. System bars appearing above a
        // portrait recording must not resize or displace the picture.
        PlayerControlView controls = surface.findViewById(androidx.media3.ui.R.id.exo_controller);
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            int l, t, r, b;
            if (Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets safe = insets.getInsetsIgnoringVisibility(
                        WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                l = safe.left; t = safe.top; r = safe.right; b = safe.bottom;
            } else {
                l = insets.getStableInsetLeft(); t = insets.getStableInsetTop();
                r = insets.getStableInsetRight(); b = insets.getStableInsetBottom();
            }
            top.setPadding(l + dp(6), t + dp(4), r + dp(6), dp(20));
            error.setPadding(l + dp(24), t, r + dp(24), b);
            if (controls != null) controls.setPadding(l, t, r, b);
            return insets;
        });
        setContentView(root);
        surface.setControllerVisibilityListener((PlayerView.ControllerVisibilityListener)
                visibility -> showChrome(failed || visibility == View.VISIBLE));
        // A screen recording can contain its own status and navigation bars.
        // Never draw another set over the recording. Edge swipes still reveal them.
        enterImmersiveMode();
        header.setVisibility(View.INVISIBLE);
        surface.setControllerAutoShow(false);

        String path = getIntent().getStringExtra(EXTRA_PATH);
        if (!((ClaudexApplication) getApplication()).isInternalMediaPath(path)) {
            showError("Tệp video không còn khả dụng.");
            return;
        }
        media = Uri.fromFile(new File(path));
        if (state != null) {
            position = state.getLong("position");
            play = state.getBoolean("play", true);
        }
    }

    private void showChrome(boolean show) {
        header.animate().cancel();
        if (show) header.setVisibility(View.VISIBLE);
        header.animate().alpha(show ? 1f : 0f).setDuration(160)
                .withEndAction(() -> { if (!show) header.setVisibility(View.INVISIBLE); }).start();
    }

    private void enterImmersiveMode() {
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController bars = getWindow().getInsetsController();
            if (bars == null) return;
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        } else {
            int layout = View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION;
            getWindow().getDecorView().setSystemUiVisibility(layout
                    | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
        }
    }

    @Override protected void onStart() {
        super.onStart();
        if (media == null || failed) return;
        player = new ExoPlayer.Builder(this).build();
        player.setAudioAttributes(AudioAttributes.DEFAULT, true);
        player.setHandleAudioBecomingNoisy(true);
        player.addListener(new Player.Listener() {
            @Override public void onPlayWhenReadyChanged(boolean ready, int reason) {
                if (!ready && !failed) surface.showController();
            }
            @Override public void onPlaybackStateChanged(int state) {
                if (state == Player.STATE_ENDED) surface.showController();
                if (state != Player.STATE_READY) return;
                surface.setControllerAutoShow(true);
                if (!player.getPlayWhenReady()) surface.showController();
                boolean canSkip = player.getDuration() > player.getSeekForwardIncrement()
                        && player.getDuration() > player.getSeekBackIncrement();
                surface.setShowRewindButton(canSkip);
                surface.setShowFastForwardButton(canSkip);
            }
            @Override public void onIsPlayingChanged(boolean playing) {
                surface.setKeepScreenOn(playing);
            }
            @Override public void onPlayerError(PlaybackException cause) {
                showError("Không phát được video này.");
            }
        });
        surface.setPlayer(player);
        player.setMediaItem(MediaItem.fromUri(media), position);
        player.setPlayWhenReady(play);
        player.prepare();
    }

    private void showError(String message) {
        failed = true;
        surface.setUseController(false);
        surface.setVisibility(View.GONE);
        error.setText(message);
        error.setVisibility(View.VISIBLE);
        showChrome(true);
    }

    @Override protected void onPause() {
        if (player != null) {
            play = player.getPlayWhenReady() && player.getPlaybackState() != Player.STATE_ENDED;
            player.pause();
        }
        super.onPause();
    }

    @Override protected void onResume() {
        super.onResume();
        if (player != null && play && !failed) player.play();
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putLong("position", player == null ? position : player.getCurrentPosition());
        state.putBoolean("play", play);
    }

    @Override protected void onStop() {
        if (player != null) {
            position = player.getCurrentPosition();
            surface.setPlayer(null);
            player.release();
            player = null;
        }
        super.onStop();
    }
}
