package com.riseon.cockdex.rust;

import android.app.Activity;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;

import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Private bridge from the native Slint activity to Android's document picker.
 *
 * The activity is deliberately non-exported.  It launches ACTION_OPEN_DOCUMENT,
 * copies the selected content into the app's private files directory, and
 * writes a tiny state file consumed by native-ui/src/android_files.rs.  No
 * content URI is exposed to Rust and no file outside the app sandbox is ever
 * returned.
 */
public final class NativeDocumentPickerActivity extends Activity {
  private static final int REQUEST_OPEN_DOCUMENT = 0x4344;
  private static final String STATE_FILE = "cockdex-document-picker.json";
  private static final long MAX_BYTES = 2L * 1024L * 1024L * 1024L;
  private final ExecutorService io = Executors.newSingleThreadExecutor();

  @Override protected void onCreate(Bundle state) {
    super.onCreate(state);
    writeState("pending", null, null);
    Intent picker = new Intent(Intent.ACTION_OPEN_DOCUMENT);
    picker.addCategory(Intent.CATEGORY_OPENABLE);
    picker.setType("image/*".equals(getIntent().getType()) ? "image/*" : "*/*");
    picker.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, false);
    try {
      startActivityForResult(picker, REQUEST_OPEN_DOCUMENT);
    } catch (Exception failure) {
      writeState("error", null, message(failure));
      finish();
    }
  }

  @Override protected void onActivityResult(int requestCode, int resultCode, Intent data) {
    super.onActivityResult(requestCode, resultCode, data);
    if (requestCode != REQUEST_OPEN_DOCUMENT) return;
    if (resultCode != RESULT_OK || data == null || data.getData() == null) {
      writeState("cancelled", null, null);
      finish();
      return;
    }
    Uri uri = data.getData();
    try {
      // The picker grant is used only for this immediate private copy.  Do
      // not persist a provider permission after the copy is complete.
      copyInBackground(uri);
    } catch (Exception failure) {
      writeState("error", null, message(failure));
    }
  }

  private String displayName(Uri uri) {
    Cursor cursor = null;
    try {
      cursor = getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME},
          null, null, null);
      if (cursor != null && cursor.moveToFirst()) {
        int index = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME);
        if (index >= 0) {
          String value = cursor.getString(index);
          if (value != null && !value.isEmpty()) return value;
        }
      }
    } finally {
      if (cursor != null) cursor.close();
    }
    return "selected-file";
  }

  static String safeName(String value) {
    if (value == null) return "selected-file";
    StringBuilder filtered = new StringBuilder(value.length());
    for (int offset = 0; offset < value.length();) {
      int codePoint = value.codePointAt(offset);
      offset += Character.charCount(codePoint);
      // Keep Unicode names (including Vietnamese), spaces, and punctuation;
      // only remove controls and path separators so the copy stays private.
      if (Character.isISOControl(codePoint) || codePoint == '/' || codePoint == '\\') continue;
      filtered.appendCodePoint(codePoint);
    }
    String name = filtered.toString().trim();
    if (name.isEmpty() || name.equals(".") || name.equals("..")) return "selected-file";
    return name;
  }

  private void copy(Uri uri, File destination) throws Exception {
    try (InputStream input = getContentResolver().openInputStream(uri);
         OutputStream output = new FileOutputStream(destination)) {
      if (input == null) throw new IllegalStateException("document stream unavailable");
      byte[] buffer = new byte[64 * 1024];
      int count;
      long total = 0;
      while ((count = input.read(buffer)) >= 0) {
        if (count > 0) {
          total += count;
          if (total > MAX_BYTES) throw new IllegalStateException("document exceeds 2 GiB limit");
          output.write(buffer, 0, count);
        }
      }
      output.flush();
    } catch (Exception failure) {
      // A partial private file must never be presented as a successful pick.
      //noinspection ResultOfMethodCallIgnored
      destination.delete();
      throw failure;
    }
  }

  private void copyInBackground(Uri uri) {
    io.execute(() -> {
      try {
        File directory = new File(new File(getFilesDir(), "native-picker"), UUID.randomUUID().toString());
        if (!directory.isDirectory() && !directory.mkdirs()) {
          throw new IllegalStateException("private picker directory unavailable");
        }
        String displayName = displayName(uri);
        File destination = new File(directory, safeName(displayName));
        copy(uri, destination);
        writeState("selected", destination.getAbsolutePath(), displayName);
      } catch (Exception failure) {
        writeState("error", null, message(failure));
      } finally {
        runOnUiThread(this::finish);
      }
    });
  }

  private void writeState(String status, String path, String detail) {
    try {
      JSONObject value = new JSONObject();
      value.put("state", status);
      if (path != null) value.put("path", path);
      if (detail != null) {
        if ("selected".equals(status)) value.put("display_name", detail);
        else value.put("error", detail);
      }
      File state = new File(getFilesDir(), STATE_FILE);
      File temporary = new File(getFilesDir(), STATE_FILE + ".tmp");
      try (FileOutputStream output = new FileOutputStream(temporary)) {
        output.write(value.toString().getBytes(StandardCharsets.UTF_8));
        output.flush();
        output.getFD().sync();
      }
      if (!temporary.renameTo(state)) {
        //noinspection ResultOfMethodCallIgnored
        state.delete();
        if (!temporary.renameTo(state)) throw new IllegalStateException("picker state commit failed");
      }
    } catch (Exception ignored) {
      // Rust will report a pending picker until a later invocation; there is
      // no safe way to manufacture a selected path after a state-write error.
    }
  }

  private static String message(Exception failure) {
    String value = failure.getMessage();
    return value == null || value.isEmpty() ? failure.getClass().getSimpleName() : value;
  }

  @Override protected void onDestroy() {
    io.shutdownNow();
    super.onDestroy();
  }
}
