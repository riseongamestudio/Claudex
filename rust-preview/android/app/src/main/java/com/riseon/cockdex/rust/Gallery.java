package com.riseon.cockdex.rust;

import android.Manifest;
import android.app.Activity;
import android.content.*;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.graphics.*;
import android.net.Uri;
import android.os.*;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.util.Base64;
import android.util.Size;
import android.webkit.WebView;
import org.json.*;
import java.io.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicLong;

/** Optional image-input route. Generic document inputs must retain the existing system picker. */
public final class Gallery {
 public static final int MEDIA_PERMISSION=201,CAMERA_PERMISSION=202,CAMERA_RESULT=203,DOCUMENT_RESULT=204;
 public interface Callback {void emit(String json);void files(Uri[] uris);}
 private final Activity activity;
 private final Callback callback;
 private final ExecutorService io=Executors.newSingleThreadExecutor(r->{Thread t=new Thread(r,"cockdex-gallery");t.setDaemon(true);return t;});
 private final ThreadPoolExecutor thumbs=new ThreadPoolExecutor(2,2,15,TimeUnit.SECONDS,new ArrayBlockingQueue<>(64),r->{Thread t=new Thread(r,"cockdex-thumbnails");t.setDaemon(true);return t;},new ThreadPoolExecutor.AbortPolicy());
 private final Map<String,Uri> media=new ConcurrentHashMap<>();
 private final Set<String> loading=ConcurrentHashMap.newKeySet();
 private final AtomicLong generation=new AtomicLong();
 private long before=Long.MAX_VALUE;
 private boolean paging,opened;
 private Uri pendingCamera;
 public Gallery(Activity activity,Callback callback){this.activity=activity;this.callback=callback;String saved=activity.getPreferences(0).getString("gallery.camera","");if(!saved.isEmpty())pendingCamera=Uri.parse(saved);}
 /** Call once from WebView.onPageFinished, after the main app script has initialized. */
 public void install(WebView web){try(InputStream in=activity.getAssets().open("gallery.js")){ByteArrayOutputStream out=new ByteArrayOutputStream();byte[] b=new byte[8192];int n;while((n=in.read(b))>0)out.write(b,0,n);web.evaluateJavascript(out.toString("UTF-8"),null);}catch(Exception ignored){}}
 public void open(){generation.incrementAndGet();opened=true;before=Long.MAX_VALUE;media.clear();loading.clear();emit(new JSONObject(),"open");page();}
 /** Bridge: Local.galleryRequest(action,json) must dispatch this method on the activity UI thread. */
 public void request(String action,String raw){try{JSONObject p=new JSONObject(raw==null?"{}":raw);switch(action){case "more":page();break;case "access":access();break;case "thumb":thumbnail(p.getString("id"));break;case "camera":camera();break;case "clipboard":clipboard();break;case "documents":documents();break;case "commit":JSONArray ids=p.getJSONArray("ids");ArrayList<Uri> selected=new ArrayList<>();for(int i=0;i<ids.length();i++){Uri u=media.get(ids.getString(i));if(u!=null)selected.add(u);}if(!selected.isEmpty())finish(selected.toArray(new Uri[0]));break;case "cancel":finish(null);break;default:break;}}catch(Exception e){error("Chưa chọn được ảnh. Hãy thử lại.");}}
 private boolean granted(String permission){return activity.checkSelfPermission(permission)==PackageManager.PERMISSION_GRANTED;}
 private boolean images(){return Build.VERSION.SDK_INT>=33?granted(Manifest.permission.READ_MEDIA_IMAGES):granted(Manifest.permission.READ_EXTERNAL_STORAGE);}
 private boolean videos(){return Build.VERSION.SDK_INT>=33?granted(Manifest.permission.READ_MEDIA_VIDEO):granted(Manifest.permission.READ_EXTERNAL_STORAGE);}
 private boolean partial(){return Build.VERSION.SDK_INT>=34&&granted(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED);}
 private void access(){String[] permissions=Build.VERSION.SDK_INT>=34?new String[]{Manifest.permission.READ_MEDIA_IMAGES,Manifest.permission.READ_MEDIA_VIDEO,Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED}:Build.VERSION.SDK_INT>=33?new String[]{Manifest.permission.READ_MEDIA_IMAGES,Manifest.permission.READ_MEDIA_VIDEO}:new String[]{Manifest.permission.READ_EXTERNAL_STORAGE};activity.requestPermissions(permissions,MEDIA_PERMISSION);}
 private synchronized void page(){if(!opened||paging)return;boolean image=images(),video=videos(),limited=partial();if(!image&&!video&&!limited){try{emit(new JSONObject().put("items",new JSONArray()).put("permission",false).put("more",false),"page");}catch(Exception ignored){}return;}paging=true;long gen=generation.get(),bound=before;io.execute(()->{try{
  String types=limited||image&&video?"(media_type=1 OR media_type=3)":image?"media_type=1":"media_type=3";
  Bundle query=new Bundle();query.putString(ContentResolver.QUERY_ARG_SQL_SELECTION,types+" AND _id < ?");query.putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS,new String[]{Long.toString(bound)});query.putStringArray(ContentResolver.QUERY_ARG_SORT_COLUMNS,new String[]{"_id"});query.putInt(ContentResolver.QUERY_ARG_SORT_DIRECTION,ContentResolver.QUERY_SORT_DIRECTION_DESCENDING);query.putInt(ContentResolver.QUERY_ARG_LIMIT,49);
  Uri collection=MediaStore.Files.getContentUri("external");JSONArray items=new JSONArray();long last=bound;boolean more=false;
  try(Cursor c=activity.getContentResolver().query(collection,new String[]{"_id","_display_name","mime_type","_size"},query,null)){if(c!=null)while(c.moveToNext()){if(items.length()==48){more=true;break;}long id=c.getLong(0);Uri uri=ContentUris.withAppendedId(collection,id);String token="media-"+id;JSONObject row=new JSONObject().put("id",token).put("name",c.getString(1)).put("mime",c.getString(2)).put("size",c.getLong(3));items.put(row);if(gen==generation.get())media.put(token,uri);last=id;}}
  final long next=last;JSONObject result=new JSONObject().put("items",items).put("permission",true).put("limited",limited).put("more",more);
  activity.runOnUiThread(()->{if(gen==generation.get()&&opened){before=next;emit(result,"page");}});
 }catch(Exception e){if(gen==generation.get())error("Chưa đọc được thư viện. Bạn vẫn có thể chọn ảnh bằng ứng dụng Tệp.");}finally{synchronized(Gallery.this){paging=false;}}});}
 private void thumbnail(String id){Uri uri=media.get(id);if(uri==null||!opened||!loading.add(id))return;long gen=generation.get();try{thumbs.execute(()->{Bitmap bitmap=null;try{
  if(gen!=generation.get())return;
  int edge=Math.max(240,Math.min(480,activity.getResources().getDisplayMetrics().widthPixels/3));
  if(Build.VERSION.SDK_INT>=29)bitmap=activity.getContentResolver().loadThumbnail(uri,new Size(edge,edge),null);
  else{String mime=activity.getContentResolver().getType(uri);if(mime!=null&&mime.startsWith("video/"))bitmap=MediaStore.Video.Thumbnails.getThumbnail(activity.getContentResolver(),ContentUris.parseId(uri),MediaStore.Video.Thumbnails.MINI_KIND,null);else{BitmapFactory.Options options=new BitmapFactory.Options();options.inJustDecodeBounds=true;try(InputStream in=activity.getContentResolver().openInputStream(uri)){BitmapFactory.decodeStream(in,null,options);}options.inSampleSize=Math.max(1,Math.max(options.outWidth,options.outHeight)/edge);options.inJustDecodeBounds=false;try(InputStream in=activity.getContentResolver().openInputStream(uri)){bitmap=BitmapFactory.decodeStream(in,null,options);}}}
  if(bitmap==null)return;ByteArrayOutputStream out=new ByteArrayOutputStream();bitmap.compress(Bitmap.CompressFormat.JPEG,84,out);String data="data:image/jpeg;base64,"+Base64.encodeToString(out.toByteArray(),Base64.NO_WRAP);JSONObject result=new JSONObject().put("id",id).put("data",data);if(gen==generation.get())emit(result,"thumb");
 }catch(Exception ignored){}finally{if(bitmap!=null)bitmap.recycle();loading.remove(id);}});}catch(RejectedExecutionException e){loading.remove(id);}}
 private void camera(){if(!granted(Manifest.permission.CAMERA)){activity.requestPermissions(new String[]{Manifest.permission.CAMERA},CAMERA_PERMISSION);return;}try{
  File dir=new File(activity.getCacheDir(),"gallery-captures");if(!dir.isDirectory()&&!dir.mkdir())throw new IOException();String name=java.util.UUID.randomUUID()+".jpg";pendingCamera=Uri.parse("content://"+activity.getPackageName()+".gallery/"+name);activity.getPreferences(0).edit().putString("gallery.camera",pendingCamera.toString()).commit();
  Intent intent=new Intent(MediaStore.ACTION_IMAGE_CAPTURE).putExtra(MediaStore.EXTRA_OUTPUT,pendingCamera).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION|Intent.FLAG_GRANT_WRITE_URI_PERMISSION);intent.setClipData(ClipData.newRawUri("Ảnh chụp",pendingCamera));activity.startActivityForResult(intent,CAMERA_RESULT);
 }catch(Exception e){error("Không mở được máy ảnh. Bạn có thể chọn ảnh từ Tệp.");}}
 private void documents(){try{Intent intent=new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_MIME_TYPES,new String[]{"image/*","video/*"}).putExtra(Intent.EXTRA_ALLOW_MULTIPLE,true).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);activity.startActivityForResult(intent,DOCUMENT_RESULT);}catch(Exception e){error("Không mở được ứng dụng Tệp.");}}
 private void clipboard(){try{ClipboardManager manager=(ClipboardManager)activity.getSystemService(Context.CLIPBOARD_SERVICE);ClipData clip=manager.getPrimaryClip();ArrayList<Uri> selected=new ArrayList<>();if(clip!=null)for(int i=0;i<clip.getItemCount();i++){Uri uri=clip.getItemAt(i).getUri();if(uri==null)continue;String mime=activity.getContentResolver().getType(uri);if(mime!=null&&mime.startsWith("image/")){try(ParcelFileDescriptor file=activity.getContentResolver().openFileDescriptor(uri,"r")){if(file!=null)selected.add(uri);}}}if(selected.isEmpty())error("Clipboard chưa có ảnh có thể đọc. Hãy sao chép ảnh rồi thử lại.");else finish(selected.toArray(new Uri[0]));}catch(Exception e){error("Không đọc được ảnh từ clipboard.");}}
 public boolean permissionResult(int request,String[] permissions,int[] grants){if((request==MEDIA_PERMISSION||request==CAMERA_PERMISSION)&&!opened)return true;if(request==MEDIA_PERMISSION){before=Long.MAX_VALUE;media.clear();emit(new JSONObject(),"open");page();return true;}if(request==CAMERA_PERMISSION){if(granted(Manifest.permission.CAMERA))camera();else error("Bạn chưa cho phép dùng máy ảnh.");return true;}return false;}
 public boolean activityResult(int request,int result,Intent data){if(request==CAMERA_RESULT){Uri capture=pendingCamera;pendingCamera=null;activity.getPreferences(0).edit().remove("gallery.camera").commit();if(result==Activity.RESULT_OK&&capture!=null){try(ParcelFileDescriptor file=activity.getContentResolver().openFileDescriptor(capture,"r")){if(file!=null&&file.getStatSize()>0){finish(new Uri[]{capture});return true;}}catch(Exception ignored){}error("Chưa nhận được ảnh chụp. Hãy thử lại.");}return true;}if(request==DOCUMENT_RESULT){if(result==Activity.RESULT_OK&&data!=null){ArrayList<Uri> out=new ArrayList<>();if(data.getClipData()!=null)for(int i=0;i<data.getClipData().getItemCount();i++)out.add(data.getClipData().getItemAt(i).getUri());else if(data.getData()!=null)out.add(data.getData());if(!out.isEmpty())finish(out.toArray(new Uri[0]));}return true;}return false;}
 private void finish(Uri[] uris){generation.incrementAndGet();opened=false;emit(new JSONObject(),"close");callback.files(uris);}
 private void emit(JSONObject value,String type){try{value.put("type",type);String json=value.toString();activity.runOnUiThread(()->callback.emit(json));}catch(Exception ignored){}}
 private void error(String message){try{emit(new JSONObject().put("message",message),"error");}catch(Exception ignored){}}
 public void close(){generation.incrementAndGet();opened=false;io.shutdownNow();thumbs.shutdownNow();}

 /** Only random, generated camera JPEG names are accessible; never accepts arbitrary paths. */
 public static final class CaptureProvider extends ContentProvider {
  public boolean onCreate(){return true;}
  private File file(Uri uri)throws FileNotFoundException{String name=uri.getLastPathSegment();if(name==null||!name.matches("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\\.jpg"))throw new FileNotFoundException();return new File(new File(getContext().getCacheDir(),"gallery-captures"),name);}
  public String getType(Uri uri){return "image/jpeg";}
  public Cursor query(Uri uri,String[] projection,String selection,String[] args,String order){try{File f=file(uri);MatrixCursor c=new MatrixCursor(new String[]{OpenableColumns.DISPLAY_NAME,OpenableColumns.SIZE});c.addRow(new Object[]{f.getName(),f.length()});return c;}catch(Exception e){return null;}}
  public ParcelFileDescriptor openFile(Uri uri,String mode)throws FileNotFoundException{return ParcelFileDescriptor.open(file(uri),"r".equals(mode)?ParcelFileDescriptor.MODE_READ_ONLY:ParcelFileDescriptor.MODE_READ_WRITE|ParcelFileDescriptor.MODE_CREATE|ParcelFileDescriptor.MODE_TRUNCATE);}
  public Uri insert(Uri uri,ContentValues value){throw new UnsupportedOperationException();}public int update(Uri uri,ContentValues value,String selection,String[] args){throw new UnsupportedOperationException();}public int delete(Uri uri,String selection,String[] args){throw new UnsupportedOperationException();}
 }
}
