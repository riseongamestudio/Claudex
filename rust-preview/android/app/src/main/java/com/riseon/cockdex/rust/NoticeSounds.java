package com.riseon.cockdex.rust;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.FileNotFoundException;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/** Read-only provider of two generated sounds; caller paths never select private application files. */
public final class NoticeSounds extends ContentProvider {
 public boolean onCreate(){return true;}
 private boolean question(Uri uri)throws FileNotFoundException{
  String path=uri.getPath();if("/question.wav".equals(path))return true;if("/completed.wav".equals(path))return false;throw new FileNotFoundException();
 }
 public String getType(Uri uri){try{question(uri);return "audio/wav";}catch(Exception e){return null;}}
 public Cursor query(Uri uri,String[] projection,String selection,String[] args,String order){
  try{boolean q=question(uri);MatrixCursor c=new MatrixCursor(new String[]{OpenableColumns.DISPLAY_NAME,OpenableColumns.SIZE});c.addRow(new Object[]{q?"question.wav":"completed.wav",sound(q).length});return c;}catch(Exception e){return null;}
 }
 public ParcelFileDescriptor openFile(Uri uri,String mode)throws FileNotFoundException{
  if(!"r".equals(mode))throw new FileNotFoundException();boolean q=question(uri);final byte[] bytes=sound(q);
  // MediaPlayer needs a seekable descriptor. Only these two generated files can ever be opened.
  try{File dir=new File(getContext().getFilesDir(),"notice-sounds-v1");if(!dir.isDirectory()&&!dir.mkdir())throw new Exception();File file=new File(dir,q?"question.wav":"completed.wav");synchronized(NoticeSounds.class){if(!file.isFile()||file.length()!=bytes.length){try(FileOutputStream out=new FileOutputStream(file)){out.write(bytes);out.getFD().sync();}}}return ParcelFileDescriptor.open(file,ParcelFileDescriptor.MODE_READ_ONLY);}catch(Exception e){throw new FileNotFoundException();}
 }
 private static byte[] sound(boolean question){
  final int rate=22050,samples=(int)(rate*(question?.48:.24));ByteBuffer b=ByteBuffer.allocate(44+samples*2).order(ByteOrder.LITTLE_ENDIAN);
  b.put(new byte[]{'R','I','F','F'}).putInt(36+samples*2).put(new byte[]{'W','A','V','E','f','m','t',' '}).putInt(16).putShort((short)1).putShort((short)1).putInt(rate).putInt(rate*2).putShort((short)2).putShort((short)16).put(new byte[]{'d','a','t','a'}).putInt(samples*2);
  for(int i=0;i<samples;i++){double t=(double)i/rate,f=question?(t<.20?880:1175):660;double start=question&&t>=.26?.26:0,end=question?(t<.20?.20:.48):.24;double gain=Math.min(1,Math.min((t-start)/.018,(end-t)/.04));if(question&&t>=.20&&t<.26)gain=0;b.putShort((short)(Math.sin(2*Math.PI*f*t)*Math.max(0,gain)*6500));}return b.array();
 }
 public Uri insert(Uri uri,ContentValues values){throw new UnsupportedOperationException();}
 public int update(Uri uri,ContentValues values,String selection,String[] args){throw new UnsupportedOperationException();}
 public int delete(Uri uri,String selection,String[] args){throw new UnsupportedOperationException();}
}
