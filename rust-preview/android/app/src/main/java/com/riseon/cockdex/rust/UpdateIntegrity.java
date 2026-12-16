package com.riseon.cockdex.rust;

import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.security.MessageDigest;

/** Bounded streaming integrity policy shared by download and pre-installer revalidation. */
final class UpdateIntegrity {
 interface Progress {void bytes(long count);}
 static void transfer(InputStream input,OutputStream output,long expected,String sha256,Progress progress)throws Exception{
  if(expected<=0||expected>ReleaseCheck.MAX_APK_BYTES||sha256==null||!sha256.matches("[a-f0-9]{64}"))throw new IOException("Invalid APK integrity metadata");
  MessageDigest digest=MessageDigest.getInstance("SHA-256");long count=0,start=System.nanoTime(),last=start;byte[] buffer=new byte[65536];int read;
  while((read=input.read(buffer))!=-1){
   if(Thread.currentThread().isInterrupted()||System.nanoTime()-start>15L*60*1000000000)throw new IOException("Update interrupted or expired");
   count+=read;if(count>expected)throw new IOException("APK exceeds expected size");
   if(output!=null)output.write(buffer,0,read);digest.update(buffer,0,read);
   long now=System.nanoTime();if(progress!=null&&now-last>=500000000){last=now;progress.bytes(count);}
  }
  if(count!=expected||!sha256.equals(hex(digest.digest())))throw new IOException("APK SHA-256/size mismatch");
 }
 static void verify(File file,long expected,String sha256)throws Exception{
  if(!file.isFile()||file.length()!=expected)throw new IOException("APK size mismatch");
  try(InputStream input=new FileInputStream(file)){transfer(input,null,expected,sha256,null);}
 }
 static String hex(byte[] bytes){StringBuilder value=new StringBuilder();for(byte b:bytes)value.append(String.format(java.util.Locale.ROOT,"%02x",b&255));return value.toString();}
}
