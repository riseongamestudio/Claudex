package com.riseon.cockdex.rust;

import android.Manifest;
import android.app.Activity;
import android.content.ContentProvider;
import android.content.ContentUris;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.database.ContentObserver;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Rect;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.provider.Settings;
import android.util.Size;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingDeque;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.regex.Pattern;

/**
 * Recent photos and videos for the native media panel (native-ui/src/android_gallery.rs).
 *
 * Every entry point returns at once. Work happens on background threads and the
 * results are queued for {@link #next()}: a leading 'J' is a UTF-8 JSON event,
 * a leading 'T' is a thumbnail (id, width, height, then RGBA pixels).
 */
public final class NativeGallery {
  private static final int PERMISSION_REQUEST = 0x4347;
  private static final long MAX_BYTES = 2L * 1024L * 1024L * 1024L;
  private static final String PREFERENCES = "cockdex-gallery";

  private static final ConcurrentLinkedQueue<byte[]> events = new ConcurrentLinkedQueue<>();
  private static final ExecutorService queries = Executors.newSingleThreadExecutor();
  private static final ExecutorService copies = Executors.newSingleThreadExecutor();
  private static final LinkedBlockingDeque<Runnable> thumbnailQueue = new LinkedBlockingDeque<>();
  private static final ThreadPoolExecutor thumbnails =
      new ThreadPoolExecutor(2, 2, 10, TimeUnit.SECONDS, thumbnailQueue);
  static {
    thumbnails.allowCoreThreadTimeOut(true);
  }
  private static final java.util.Set<Long> decoding =
      java.util.concurrent.ConcurrentHashMap.newKeySet();
  private static boolean observing;

  private NativeGallery() {}

  private static boolean granted(Context context, String permission) {
    return context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
  }

  /** 0: no access. 1: whole library. 2: only the items the user picked (Android 14). */
  private static int access(Context context) {
    if (Build.VERSION.SDK_INT < 33) {
      return granted(context, Manifest.permission.READ_EXTERNAL_STORAGE) ? 1 : 0;
    }
    if (granted(context, Manifest.permission.READ_MEDIA_IMAGES)
        || granted(context, Manifest.permission.READ_MEDIA_VIDEO)) {
      return 1;
    }
    return Build.VERSION.SDK_INT >= 34
        && granted(context, Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) ? 2 : 0;
  }

  /** Access in the low bits, plus 8 while the activity window has focus. */
  public static int state(Activity activity) {
    return access(activity) | (activity.hasWindowFocus() ? 8 : 0);
  }

  private static String[] permissions() {
    if (Build.VERSION.SDK_INT >= 34) {
      return new String[] {Manifest.permission.READ_MEDIA_IMAGES,
          Manifest.permission.READ_MEDIA_VIDEO,
          Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED};
    }
    if (Build.VERSION.SDK_INT >= 33) {
      return new String[] {Manifest.permission.READ_MEDIA_IMAGES,
          Manifest.permission.READ_MEDIA_VIDEO};
    }
    return new String[] {Manifest.permission.READ_EXTERNAL_STORAGE};
  }

  /**
   * automatic: ask only the first time ever. Otherwise the user tapped the button:
   * ask again, or open the app settings once Android no longer shows the dialog.
   */
  public static void requestAccess(Activity activity, boolean automatic) {
    activity.runOnUiThread(() -> {
      SharedPreferences preferences =
          activity.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE);
      boolean asked = preferences.getBoolean("asked", false);
      if (automatic && (asked || access(activity) != 0)) return;
      String[] wanted = permissions();
      boolean blocked = asked && access(activity) == 0
          && !activity.shouldShowRequestPermissionRationale(wanted[0]);
      // Android 13+ stops showing the dialog after two refusals. The first
      // refusal reports a rationale, a dismissed dialog does not count.
      if (blocked && preferences.getBoolean("refused", false)) {
        try {
          activity.startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
              Uri.fromParts("package", activity.getPackageName(), null)));
          return;
        } catch (Exception ignored) {
          // Fall through to the permission request.
        }
      }
      if (asked && activity.shouldShowRequestPermissionRationale(wanted[0])) {
        preferences.edit().putBoolean("refused", true).apply();
      }
      preferences.edit().putBoolean("asked", true).apply();
      activity.requestPermissions(wanted, PERMISSION_REQUEST);
    });
  }

  static void send(JSONObject event) {
    byte[] json = event.toString().getBytes(StandardCharsets.UTF_8);
    byte[] message = new byte[json.length + 1];
    message[0] = 'J';
    System.arraycopy(json, 0, message, 1, json.length);
    events.add(message);
  }

  static void send(String type, String key, Object value) {
    try {
      send(new JSONObject().put("type", type).put(key, value));
    } catch (Exception ignored) {
      // Only strings and numbers are put here.
    }
  }

  /** The oldest queued result, or null. */
  public static byte[] next() {
    return events.poll();
  }

  private static void observe(Context context) {
    if (observing) return;
    observing = true;
    ContentObserver observer = new ContentObserver(new Handler(Looper.getMainLooper())) {
      @Override public void onChange(boolean selfChange) {
        send("changed", "at", System.currentTimeMillis());
      }
    };
    context.getContentResolver().registerContentObserver(
        MediaStore.Images.Media.EXTERNAL_CONTENT_URI, true, observer);
    context.getContentResolver().registerContentObserver(
        MediaStore.Video.Media.EXTERNAL_CONTENT_URI, true, observer);
  }

  private static long videoDuration(Context context, long id) {
    try (Cursor cursor = context.getContentResolver().query(
        ContentUris.withAppendedId(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, id),
        new String[] {MediaStore.Video.VideoColumns.DURATION}, null, null, null)) {
      return cursor != null && cursor.moveToFirst() ? cursor.getLong(0) : 0;
    } catch (Exception ignored) {
      return 0;
    }
  }

  /** One page, newest first, strictly older than (beforeAdded, beforeId). */
  public static void query(Activity activity, long ticket, long beforeAdded, long beforeId,
      int limit) {
    Context context = activity.getApplicationContext();
    queries.execute(() -> {
      try {
        observe(context);
        JSONArray items = new JSONArray();
        boolean more = false;
        if (access(context) != 0) {
          boolean hasDuration = Build.VERSION.SDK_INT >= 29;
          String[] projection = hasDuration
              ? new String[] {"_id", "media_type", "date_added", "duration"}
              : new String[] {"_id", "media_type", "date_added"};
          String selection = "(media_type=1 OR media_type=3) AND "
              + "(date_added<? OR (date_added=? AND _id<?))";
          String[] arguments = {Long.toString(beforeAdded), Long.toString(beforeAdded),
              Long.toString(beforeId)};
          try (Cursor cursor = context.getContentResolver().query(
              MediaStore.Files.getContentUri("external"), projection, selection, arguments,
              "date_added DESC, _id DESC")) {
            while (cursor != null && cursor.moveToNext()) {
              if (items.length() == limit) {
                more = true;
                break;
              }
              long id = cursor.getLong(0);
              boolean video = cursor.getInt(1) == 3;
              long duration = !video ? 0
                  : hasDuration ? cursor.getLong(3) : videoDuration(context, id);
              items.put(new JSONObject().put("id", id).put("video", video)
                  .put("added", cursor.getLong(2)).put("duration", duration));
            }
          }
        }
        send(new JSONObject().put("type", "page").put("ticket", ticket)
            .put("items", items).put("more", more));
      } catch (Exception failure) {
        send("queryFailed", "ticket", ticket);
      }
    });
  }

  private static Uri uri(long id, boolean video) {
    return ContentUris.withAppendedId(video ? MediaStore.Video.Media.EXTERNAL_CONTENT_URI
        : MediaStore.Images.Media.EXTERNAL_CONTENT_URI, id);
  }

  /** Replace the pending thumbnail work with exactly these items. */
  public static void thumbnails(Activity activity, long[] ids, boolean[] videos, int pixels) {
    Context context = activity.getApplicationContext();
    thumbnailQueue.clear();
    for (int index = 0; index < ids.length; index++) {
      long id = ids[index];
      boolean video = videos[index];
      thumbnails.execute(() -> {
        if (!decoding.add(id)) return;
        try {
          thumbnail(context, id, video, pixels);
        } catch (Throwable failure) {
          send("noThumbnail", "id", id);
        } finally {
          decoding.remove(id);
        }
      });
    }
  }

  @SuppressWarnings("deprecation")
  private static Bitmap legacyThumbnail(Context context, long id, boolean video) {
    if (video) {
      return MediaStore.Video.Thumbnails.getThumbnail(context.getContentResolver(), id,
          MediaStore.Video.Thumbnails.MINI_KIND, null);
    }
    Bitmap bitmap = MediaStore.Images.Thumbnails.getThumbnail(context.getContentResolver(), id,
        MediaStore.Images.Thumbnails.MINI_KIND, null);
    int degrees = 0;
    try (Cursor cursor = context.getContentResolver().query(uri(id, false),
        new String[] {"orientation"}, null, null, null)) {
      if (cursor != null && cursor.moveToFirst()) degrees = cursor.getInt(0);
    }
    if (bitmap == null || degrees == 0) return bitmap;
    Matrix matrix = new Matrix();
    matrix.postRotate(degrees);
    return Bitmap.createBitmap(bitmap, 0, 0, bitmap.getWidth(), bitmap.getHeight(), matrix, true);
  }

  private static void thumbnail(Context context, long id, boolean video, int pixels)
      throws Exception {
    Bitmap source = Build.VERSION.SDK_INT >= 29
        ? context.getContentResolver().loadThumbnail(uri(id, video), new Size(pixels, pixels), null)
        : legacyThumbnail(context, id, video);
    if (source == null) {
      send("noThumbnail", "id", id);
      return;
    }
    // Centre-crop to the square cell, so no more than the shown pixels are kept.
    int side = Math.min(source.getWidth(), source.getHeight());
    int size = Math.min(pixels, side);
    Bitmap square = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
    Rect from = new Rect((source.getWidth() - side) / 2, (source.getHeight() - side) / 2,
        (source.getWidth() + side) / 2, (source.getHeight() + side) / 2);
    new Canvas(square).drawBitmap(source, from, new Rect(0, 0, size, size),
        new Paint(Paint.FILTER_BITMAP_FLAG));
    ByteBuffer message = ByteBuffer.allocate(17 + size * size * 4);
    message.put((byte) 'T').putLong(id).putInt(size).putInt(size);
    square.copyPixelsToBuffer(message);
    square.recycle();
    source.recycle();
    events.add(message.array());
  }

  /** Copy one item into the private picker directory, like the document picker does. */
  public static void copy(Activity activity, long id, boolean video) {
    Context context = activity.getApplicationContext();
    copies.execute(() -> {
      File destination = null;
      try {
        Uri item = uri(id, video);
        String name = null;
        try (Cursor cursor = context.getContentResolver().query(item,
            new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
          if (cursor != null && cursor.moveToFirst()) name = cursor.getString(0);
        }
        // The directory name carries the media id: the panel reads it back from
        // the draft to know what is selected.
        File directory = new File(new File(context.getFilesDir(), "native-picker"),
            "media-" + id + "-" + UUID.randomUUID());
        if (!directory.mkdirs()) throw new IllegalStateException("picker directory unavailable");
        destination = new File(directory, NativeDocumentPickerActivity.safeName(name));
        try (InputStream input = context.getContentResolver().openInputStream(item);
             OutputStream output = new FileOutputStream(destination)) {
          if (input == null) throw new IllegalStateException("media stream unavailable");
          byte[] buffer = new byte[64 * 1024];
          long total = 0;
          int count;
          while ((count = input.read(buffer)) >= 0) {
            total += count;
            if (total > MAX_BYTES) throw new IllegalStateException("media exceeds 2 GiB");
            output.write(buffer, 0, count);
          }
        }
        send(new JSONObject().put("type", "copied").put("id", id)
            .put("path", destination.getAbsolutePath()));
      } catch (Exception failure) {
        if (destination != null) {
          destination.delete();
          destination.getParentFile().delete();
        }
        send("copyFailed", "id", id);
      }
    });
  }

  public static void capture(Activity activity) {
    activity.runOnUiThread(() -> {
      try {
        activity.startActivity(new Intent().setClassName(activity,
            NativeCameraActivity.class.getName()));
      } catch (Exception failure) {
        send("captureFailed", "reason", "camera");
      }
    });
  }

  /** Lets the camera app write one photo into its own directory in the picker folder. */
  public static final class Captures extends ContentProvider {
    static final String AUTHORITY_SUFFIX = ".capture";
    private static final Pattern PATH = Pattern.compile(
        "/(capture-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})"
            + "/(IMG_[0-9_]+\\.jpg)");

    static File file(Context context, String path) throws FileNotFoundException {
      java.util.regex.Matcher match = PATH.matcher(path == null ? "" : path);
      if (!match.matches()) throw new FileNotFoundException();
      return new File(new File(new File(context.getFilesDir(), "native-picker"), match.group(1)),
          match.group(2));
    }

    @Override public boolean onCreate() {
      return true;
    }

    @Override public String getType(Uri uri) {
      return "image/jpeg";
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection, String[] args,
        String order) {
      try {
        File file = file(getContext(), uri.getPath());
        MatrixCursor cursor = new MatrixCursor(
            new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE});
        cursor.addRow(new Object[] {file.getName(), file.length()});
        return cursor;
      } catch (FileNotFoundException failure) {
        return null;
      }
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode)
        throws FileNotFoundException {
      return ParcelFileDescriptor.open(file(getContext(), uri.getPath()),
          ParcelFileDescriptor.parseMode(mode));
    }

    @Override public Uri insert(Uri uri, ContentValues values) {
      throw new UnsupportedOperationException();
    }

    @Override public int update(Uri uri, ContentValues values, String selection, String[] args) {
      throw new UnsupportedOperationException();
    }

    @Override public int delete(Uri uri, String selection, String[] args) {
      throw new UnsupportedOperationException();
    }
  }
}
