package com.riseon.cockdex.rust;

import android.Manifest;
import android.app.Activity;
import android.content.ClipData;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Bundle;
import android.provider.MediaStore;

import java.io.File;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.UUID;

/**
 * Takes one photo with the system camera for the media panel. NativeActivity
 * cannot receive activity results, so this invisible activity does.
 */
public final class NativeCameraActivity extends Activity {
  private static final int REQUEST_PERMISSION = 0x4348;
  private static final int REQUEST_CAPTURE = 0x4349;
  private static final String PATH = "path";
  private String path;

  @Override protected void onCreate(Bundle state) {
    super.onCreate(state);
    if (state != null) {
      // Recreated while the camera or the permission dialog is still open.
      path = state.getString(PATH);
      return;
    }
    // A declared but not granted CAMERA permission makes the capture intent fail.
    if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
      requestPermissions(new String[] {Manifest.permission.CAMERA}, REQUEST_PERMISSION);
    } else {
      capture();
    }
  }

  @Override protected void onSaveInstanceState(Bundle state) {
    super.onSaveInstanceState(state);
    state.putString(PATH, path);
  }

  @Override public void onRequestPermissionsResult(int request, String[] names, int[] results) {
    if (request != REQUEST_PERMISSION) return;
    if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) {
      capture();
    } else {
      NativeGallery.send("captureFailed", "reason", "denied");
      finish();
    }
  }

  private void capture() {
    try {
      path = "/capture-" + UUID.randomUUID() + "/IMG_"
          + new SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(new Date()) + ".jpg";
      File file = NativeGallery.Captures.file(this, path);
      if (!file.getParentFile().mkdirs()) throw new IllegalStateException();
      Uri output = Uri.parse("content://" + getPackageName()
          + NativeGallery.Captures.AUTHORITY_SUFFIX + path);
      Intent intent = new Intent(MediaStore.ACTION_IMAGE_CAPTURE)
          .putExtra(MediaStore.EXTRA_OUTPUT, output)
          .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
              | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
      intent.setClipData(ClipData.newRawUri("photo", output));
      startActivityForResult(intent, REQUEST_CAPTURE);
    } catch (Exception failure) {
      discard();
      NativeGallery.send("captureFailed", "reason", "camera");
      finish();
    }
  }

  private void discard() {
    try {
      File file = NativeGallery.Captures.file(this, path);
      file.delete();
      file.getParentFile().delete();
    } catch (Exception ignored) {
      // Nothing was created.
    }
  }

  @Override protected void onActivityResult(int request, int result, Intent data) {
    super.onActivityResult(request, result, data);
    if (request != REQUEST_CAPTURE) return;
    try {
      File file = NativeGallery.Captures.file(this, path);
      if (result == RESULT_OK && file.length() > 0) {
        NativeGallery.send("captured", "path", file.getAbsolutePath());
      } else {
        discard();
        NativeGallery.send("captureFailed", "reason", "cancelled");
      }
    } catch (Exception failure) {
      NativeGallery.send("captureFailed", "reason", "camera");
    }
    finish();
  }
}
