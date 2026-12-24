package com.riseon.cockdex.rust;

import android.app.Activity;
import android.app.NativeActivity;
import android.content.Intent;
import android.os.Bundle;

import com.riseon.cockdex.ClaudexApplication;

/** Non-exported trampoline that routes one notification click to NativeActivity. */
public final class NativeNotificationClickActivity extends Activity {
  @Override protected void onCreate(Bundle state) {
    super.onCreate(state);
    String thread = getIntent().getStringExtra("noticeThread");
    if (thread != null && !thread.trim().isEmpty() && thread.length() <= 512) {
      ClaudexApplication application = (ClaudexApplication) getApplication();
      if (!application.setPendingNoticeThread(thread, getIntent().getStringExtra("noticeOwner"))) {
        finish();
        return;
      }
      Intent target = new Intent(this, NativeActivity.class)
          .putExtra("noticeThread", thread)
          .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
      startActivity(target);
    }
    finish();
  }
}
