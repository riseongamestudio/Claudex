package com.riseon.cockdex.rust;

import java.net.URL;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.IOException;
import java.security.MessageDigest;
import javax.net.ssl.HttpsURLConnection;
import org.json.JSONObject;
import org.json.JSONArray;

/** Only direct GitHub release assets for this package. Never opens arbitrary API-provided links. */
final class ReleaseCheck {
 static final class RateLimited extends IOException {
  final long retryAt;
  RateLimited(long at){super("GitHub API rate limit");retryAt=at;}
 }
 static final long MAX_APK_BYTES=512L*1024*1024;
 private static final String REPO="riseongamestudio/Cockdex";
 private static final String APK="Cockdex-android.apk";
 static final class Update {
  final String version,url,sha256;final long size;
  Update(String version,String url,String sha256,long size)throws IOException{
   if(!version.matches("[0-9]{1,8}\\.[0-9]{1,8}\\.[0-9]{1,8}")||
      !url.equals("https://github.com/"+REPO+"/releases/download/v"+version+"/"+APK)||
      !sha256.matches("[a-f0-9]{64}")||size<=0||size>MAX_APK_BYTES)throw new IOException("Invalid update metadata");
   this.version=version;this.url=url;this.sha256=sha256;this.size=size;
  }
  JSONObject json()throws Exception{return new JSONObject().put("version",version).put("url",url).put("sha256",sha256).put("size",size);}
  static Update parse(JSONObject value)throws Exception{return new Update(value.getString("version"),value.getString("url"),value.getString("sha256"),value.getLong("size"));}
 }
 static HttpsURLConnection open(String url)throws Exception{
  for(int n=0;n<4;n++){
   URL u=new URL(url);String host=u.getHost();
   if(!u.getProtocol().equals("https")||u.getUserInfo()!=null||u.getPort()!=-1||
     !(host.equals("api.github.com")||host.equals("github.com")||host.equals("release-assets.githubusercontent.com")||host.equals("objects.githubusercontent.com")))throw new IOException("Untrusted update URL");
   HttpsURLConnection c=(HttpsURLConnection)u.openConnection();
   try{
    c.setConnectTimeout(10000);c.setReadTimeout(15000);c.setInstanceFollowRedirects(false);
    c.setRequestProperty("User-Agent","Cockdex-Android");c.setRequestProperty("Accept-Encoding","identity");int status=c.getResponseCode();
    if(status==301||status==302||status==307||status==308){String next=c.getHeaderField("Location");c.disconnect();if(next==null)throw new IOException("Missing redirect");url=new URL(u,next).toString();continue;}
    if((status==403||status==429)&&host.equals("api.github.com")&&"0".equals(c.getHeaderField("X-RateLimit-Remaining"))){
     try{
      long now=System.currentTimeMillis()/1000,reset=Long.parseLong(c.getHeaderField("X-RateLimit-Reset"));
      if(reset>=now-60&&reset<=now+21600)throw new RateLimited((Math.max(now,reset)+5)*1000);
     }catch(NumberFormatException ignored){}
    }
    if(status!=200)throw new IOException("Update HTTP "+status);
    return c;
   }catch(Exception failure){c.disconnect();throw failure;}
  }
  throw new IOException("Too many update redirects");
 }
 private static byte[] get(String url,int cap)throws Exception{
   HttpsURLConnection c=open(url);
   try{
    if(c.getContentLengthLong()>cap)throw new IOException();
    try(InputStream in=c.getInputStream();ByteArrayOutputStream out=new ByteArrayOutputStream()){
     byte[] buf=new byte[8192];int size;
     while((size=in.read(buf))!=-1){if(out.size()+size>cap)throw new IOException();out.write(buf,0,size);}
     return out.toByteArray();
    }
   }finally{c.disconnect();}
 }
 static boolean newer(String candidate,String current)throws Exception{
  String[] a=candidate.split("\\."),b=current.split("-",2)[0].split("\\.");
  if(a.length!=3||b.length!=3)throw new IOException();
  for(int i=0;i<3;i++){
   int diff=Integer.compare(Integer.parseInt(a[i]),Integer.parseInt(b[i]));
   if(diff!=0)return diff>0;
  }
  return current.contains("-");
 }
 static final class Result {
  final boolean preview;
  final Update update;
  Result(boolean preview,Update update){this.preview=preview;this.update=update;}
 }
 static Result check(String current)throws Exception{
  byte[] payload=get("https://api.github.com/repos/"+REPO+"/releases?per_page=100",4194304);
  return select(current,new JSONArray(new String(payload,"UTF-8")));
 }
 static Result select(String current,JSONArray releases)throws Exception{
  boolean preview=current.contains("-");
  java.util.ArrayList<JSONObject> candidates=new java.util.ArrayList<>();
  for(int i=0;i<releases.length();i++){
   JSONObject r=releases.getJSONObject(i);
   if(r.getBoolean("draft"))continue;
   String tag=r.getString("tag_name");
   if(!tag.matches("v[0-9]{1,8}\\.[0-9]{1,8}\\.[0-9]{1,8}"))continue;
   if(tag.equals("v"+current)&&r.getBoolean("prerelease"))preview=true;
   if(!newer(tag.substring(1),current))continue;
   int index=0;
   while(index<candidates.size()&&!newer(tag.substring(1),candidates.get(index).getString("tag_name").substring(1)))index++;
   candidates.add(index,r);
  }
  int manifests=0;
  for(JSONObject r:candidates){
   if(!preview&&r.getBoolean("prerelease"))continue;
   JSONArray assets=r.getJSONArray("assets");
   boolean hasManifest=false,hasApk=false;
   for(int i=0;i<assets.length();i++){
    String name=assets.getJSONObject(i).optString("name");
    if("Cockdex-update.json".equals(name))hasManifest=true;
    if(APK.equals(name))hasApk=true;
   }
   if(!hasManifest||!hasApk)continue;
   if(++manifests>8)throw new IOException("Too many incompatible releases");
   Update update=readRelease(r);
   if(update!=null)return new Result(preview,update);
  }
  return new Result(preview,null);
 }
 private static Update readRelease(JSONObject r)throws Exception{
  String tag=r.getString("tag_name");
  String base="https://github.com/"+REPO+"/releases/download/"+tag+"/";
  JSONArray assets=r.getJSONArray("assets");JSONObject manifest=null,apk=null;
  for(int i=0;i<assets.length();i++){
   JSONObject a=assets.getJSONObject(i);String name=a.getString("name");
   if(!(base+name).equals(a.optString("browser_download_url")))continue;
   if(name.equals("Cockdex-update.json"))manifest=a;
   if(name.equals(APK))apk=a;
  }
  if(manifest==null)return null;
  byte[] bytes=get(base+"Cockdex-update.json",131072);
  StringBuilder sha=new StringBuilder("sha256:");
  for(byte b:MessageDigest.getInstance("SHA-256").digest(bytes))sha.append(String.format(java.util.Locale.ROOT,"%02x",b&255));
  if(!sha.toString().equals(manifest.getString("digest"))||manifest.getLong("size")!=bytes.length)throw new IOException();
  JSONObject m=new JSONObject(new String(bytes,"UTF-8"));
  if(!"rust".equals(m.optString("engine")))return null;
  if(m.getInt("schema")!=1||!tag.equals(m.getString("tag"))||!tag.equals("v"+m.getString("version")))throw new IOException();
  JSONArray packages=m.getJSONArray("packages");
  for(int i=0;i<packages.length();i++){
   JSONObject p=packages.getJSONObject(i);if(!"android".equals(p.getString("target")))continue;
   if(apk==null||!APK.equals(p.getString("name"))||!p.getString("sha256").matches("[a-f0-9]{64}")||
      !apk.getString("digest").equals("sha256:"+p.getString("sha256"))||apk.getLong("size")!=p.getLong("size")||p.getLong("size")<=0)throw new IOException();
   return new Update(m.getString("version"),base+APK,p.getString("sha256"),p.getLong("size"));
  }
  return null;
 }
}
