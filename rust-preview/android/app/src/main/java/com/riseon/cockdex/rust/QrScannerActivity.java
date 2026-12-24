package com.riseon.cockdex.rust;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.hardware.Camera;
import android.os.Bundle;
import android.os.SystemClock;
import android.util.Base64;
import android.view.Gravity;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.TextView;
import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.EnumMap;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import org.json.JSONObject;

/** Native offline camera scan. Dependency: com.google.zxing:core:3.5.4, Apache-2.0.
 * The Activity must be exported=false. It never opens URLs, stores images, or pairs automatically.
 */
@SuppressWarnings("deprecation")
public final class QrScannerActivity extends Activity implements SurfaceHolder.Callback {
 public static final String EXTRA_PAYLOAD="cockdex.pairing.qr";
 private static final String PREFIX="cockdex-pair:1:";
 private static final String NATIVE_PREFIX="cockdex:pair:v1:";
 private static final int CAMERA_PERMISSION=79;
 private final ExecutorService decoder=Executors.newSingleThreadExecutor();
 private final AtomicBoolean decoding=new AtomicBoolean(false),finished=new AtomicBoolean(false);
 private SurfaceView preview;
 private TextView instructions;
 private Camera camera;
 private boolean resumed=false,surfaceReady=false;
 private long lastFrame=0;

 @Override public void onCreate(Bundle saved){
  super.onCreate(saved);getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE|WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
  FrameLayout root=new FrameLayout(this);root.setBackgroundColor(Color.BLACK);
  preview=new SurfaceView(this);preview.getHolder().addCallback(this);
  root.addView(preview,new FrameLayout.LayoutParams(-1,-1));
  instructions=new TextView(this);instructions.setTextColor(Color.WHITE);instructions.setBackgroundColor(0xCC15151D);
  instructions.setTextSize(17);instructions.setPadding(24,20,24,20);instructions.setText("Đưa mã QR ghép nối trên PC vào khung hình. Camera chỉ xử lý trên điện thoại.");
  FrameLayout.LayoutParams text=new FrameLayout.LayoutParams(-1,-2,Gravity.TOP);root.addView(instructions,text);
  Button cancel=new Button(this);cancel.setText("Hủy quét");cancel.setOnClickListener(v->finish());
  FrameLayout.LayoutParams button=new FrameLayout.LayoutParams(-1,-2,Gravity.BOTTOM);button.setMargins(24,12,24,24);root.addView(cancel,button);setContentView(root);
  if(checkSelfPermission(Manifest.permission.CAMERA)!=PackageManager.PERMISSION_GRANTED)
   requestPermissions(new String[]{Manifest.permission.CAMERA},CAMERA_PERMISSION);
 }
 @Override protected void onResume(){super.onResume();resumed=true;openCamera();}
 @Override protected void onPause(){resumed=false;closeCamera();super.onPause();}
 @Override protected void onDestroy(){finished.set(true);closeCamera();decoder.shutdownNow();super.onDestroy();}
 @Override public void surfaceCreated(SurfaceHolder holder){surfaceReady=true;openCamera();}
 @Override public void surfaceChanged(SurfaceHolder holder,int format,int width,int height){}
 @Override public void surfaceDestroyed(SurfaceHolder holder){surfaceReady=false;closeCamera();}
 @Override public void onRequestPermissionsResult(int request,String[] permissions,int[] grants){
  super.onRequestPermissionsResult(request,permissions,grants);
  if(request==CAMERA_PERMISSION){if(grants.length>0&&grants[0]==PackageManager.PERMISSION_GRANTED)openCamera();
   else instructions.setText("Chưa được cấp quyền camera. Bạn có thể quay lại và nhập mã ghép nối bằng tay.");}
 }
 private void openCamera(){
  if(camera!=null||!resumed||!surfaceReady||finished.get()||checkSelfPermission(Manifest.permission.CAMERA)!=PackageManager.PERMISSION_GRANTED)return;
  try{
   int selected=0;Camera.CameraInfo info=new Camera.CameraInfo();
   for(int i=0;i<Camera.getNumberOfCameras();i++){Camera.getCameraInfo(i,info);if(info.facing==Camera.CameraInfo.CAMERA_FACING_BACK){selected=i;break;}}
   Camera.getCameraInfo(selected,info);camera=Camera.open(selected);
   Camera.Parameters params=camera.getParameters();params.setPreviewFormat(ImageFormat.NV21);
   Camera.Size best=null;for(Camera.Size size:params.getSupportedPreviewSizes())
    if(size.width<=1280&&size.height<=960&&(best==null||Math.abs(size.width*size.height-640*480)<Math.abs(best.width*best.height-640*480)))best=size;
   if(best!=null)params.setPreviewSize(best.width,best.height);
   List<String> focus=params.getSupportedFocusModes();
   if(focus!=null&&focus.contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE))params.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE);
   else if(focus!=null&&focus.contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_VIDEO))params.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_VIDEO);
   camera.setParameters(params);camera.setPreviewDisplay(preview.getHolder());
   int rotation=getWindowManager().getDefaultDisplay().getRotation();int degrees=rotation==Surface.ROTATION_90?90:rotation==Surface.ROTATION_180?180:rotation==Surface.ROTATION_270?270:0;
   int orientation=info.facing==Camera.CameraInfo.CAMERA_FACING_FRONT?(360-(info.orientation+degrees)%360)%360:(info.orientation-degrees+360)%360;
   camera.setDisplayOrientation(orientation);
   Camera.Size size=camera.getParameters().getPreviewSize();int width=size.width,height=size.height;
   for(int i=0;i<3;i++)camera.addCallbackBuffer(new byte[width*height*3/2]);
   camera.setPreviewCallbackWithBuffer((bytes,source)->{
    long now=SystemClock.elapsedRealtime();
    if(!finished.get()&&now-lastFrame>=250&&bytes!=null&&bytes.length>=width*height&&decoding.compareAndSet(false,true)){
     lastFrame=now;byte[] luminance=Arrays.copyOf(bytes,width*height);
     try{decoder.execute(()->decode(luminance,width,height));}catch(RuntimeException ignored){decoding.set(false);}
    }
    try{source.addCallbackBuffer(bytes);}catch(RuntimeException ignored){}
   });camera.startPreview();if(Camera.Parameters.FOCUS_MODE_AUTO.equals(params.getFocusMode()))try{camera.autoFocus(null);}catch(RuntimeException ignored){}
  }catch(Exception error){closeCamera();instructions.setText("Không mở được camera. Quay lại để nhập mã hoặc thử mở quét lại.");}
 }
 private void closeCamera(){Camera current=camera;camera=null;if(current!=null){try{current.setPreviewCallbackWithBuffer(null);current.stopPreview();}catch(RuntimeException ignored){}current.release();}}
 private void decode(byte[] bytes,int width,int height){
  try{
   PlanarYUVLuminanceSource source=new PlanarYUVLuminanceSource(bytes,width,height,0,0,width,height,false);
   EnumMap<DecodeHintType,Object> hints=new EnumMap<>(DecodeHintType.class);hints.put(DecodeHintType.TRY_HARDER,Boolean.TRUE);hints.put(DecodeHintType.CHARACTER_SET,"UTF-8");
   String payload=new QRCodeReader().decode(new BinaryBitmap(new HybridBinarizer(source)),hints).getText();
   String code=pairingCode(payload);
   if(code!=null&&finished.compareAndSet(false,true))runOnUiThread(()->{
    if(isFinishing()||isDestroyed())return;
    if(getIntent().getBooleanExtra("nativePairing",false)){
     ((com.riseon.cockdex.ClaudexApplication)getApplication()).setPendingPairingCode(code);
     NativeQrBridge.returnToNative(this);
    }else{
     setResult(RESULT_OK,new Intent().putExtra(EXTRA_PAYLOAD,payload));finish();
    }
   });
   else if(!finished.get())runOnUiThread(()->{if(!isDestroyed())instructions.setText("Mã này không phải mã ghép nối Claudex hợp lệ. Hãy quét mã đang hiện trên PC.");});
  }catch(Exception ignored){}finally{decoding.set(false);Arrays.fill(bytes,(byte)0);}
 }
 private static String pairingCode(String text){
  try{
   if(text!=null&&text.startsWith(NATIVE_PREFIX)){
    String code=text.substring(NATIVE_PREFIX.length());
    return validCode(code)?code:null;
   }
   if(text==null||text.length()>4096||!text.startsWith(PREFIX))return null;
   String encoded=text.substring(PREFIX.length());if(!encoded.matches("[A-Za-z0-9_-]+"))return null;
   JSONObject value=new JSONObject(new String(Base64.decode(encoded,Base64.URL_SAFE|Base64.NO_WRAP|Base64.NO_PADDING),StandardCharsets.UTF_8));
   if(value.getInt("v")!=1||!"claudex".equals(value.getString("app")))return null;
   String code=value.getString("code");if(!validCode(code)||Base64.decode(code,Base64.URL_SAFE|Base64.NO_WRAP|Base64.NO_PADDING).length!=48)return null;
   String address=value.getString("address");if("auto".equals(address))return code;
   if(!address.matches("[0-9]{1,3}(\\.[0-9]{1,3}){3}:[0-9]{1,5}"))return null;
   String[] parts=address.split(":");int port=Integer.parseInt(parts[1]);if(port<1||port>65535)return null;
   String[] octets=parts[0].split("\\.");int a=Integer.parseInt(octets[0]),b=Integer.parseInt(octets[1]);
   for(String octet:octets)if(Integer.parseInt(octet)>255)return null;
   return (a==10||a==172&&b>=16&&b<=31||a==192&&b==168)?code:null;
  }catch(Exception ignored){return null;}
 }
 private static boolean validCode(String code){
  try{
   if(code==null||!(code.matches("[A-Za-z0-9_-]{43}")||code.matches("[A-Za-z0-9_-]{64}")))return false;
   int expected=code.length()==43?32:48;
   return Base64.decode(code,Base64.URL_SAFE|Base64.NO_WRAP|Base64.NO_PADDING).length==expected;
  }catch(Exception ignored){return false;}
 }
}
