"""Offline Android paste tests: actual PastedFiles with fake URI providers; no device/app build."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
JAVA = ROOT / 'native-ui/vendor/slint-android/java/SlintAndroidJavaHelper.java'
JDK = Path(os.environ.get('JAVA_HOME', r'C:\Program Files\Android\Android Studio\jbr')) / 'bin'

STUBS = {
    'android/net/Uri.java': '''package android.net;
public final class Uri { private final String value; private Uri(String v){value=v;}
 public static Uri parse(String v){return new Uri(v);} public String getScheme(){return value.split(":")[0];}
 public String toString(){return value;} public boolean equals(Object o){return o instanceof Uri && value.equals(o.toString());}
 public int hashCode(){return value.hashCode();} }''',
    'android/content/Context.java': '''package android.content;
public abstract class Context { public Context getApplicationContext(){return this;}
 public abstract ContentResolver getContentResolver(); public abstract java.io.File getFilesDir(); }''',
    'android/content/ContentResolver.java': '''package android.content;
public abstract class ContentResolver {
 public android.database.Cursor query(android.net.Uri u,String[] p,String s,String[] a,String o){throw new SecurityException();}
 public String getType(android.net.Uri u){throw new SecurityException();}
 public abstract java.io.InputStream openInputStream(android.net.Uri u) throws java.io.IOException; }''',
    'android/content/ClipData.java': '''package android.content;
public class ClipData { private final android.net.Uri[] uris; public ClipData(android.net.Uri... u){uris=u;}
 public int getItemCount(){return uris.length;} public Item getItemAt(int i){return new Item(uris[i]);}
 public static class Item {private android.net.Uri uri; public Item(android.net.Uri u){uri=u;}
 public android.net.Uri getUri(){return uri;} } }''',
    'android/database/Cursor.java': '''package android.database;
public interface Cursor extends AutoCloseable { boolean moveToFirst(); String getString(int i); void close(); }''',
    'android/provider/OpenableColumns.java': '''package android.provider;
public class OpenableColumns {public static final String DISPLAY_NAME="name";}''',
    'android/webkit/MimeTypeMap.java': '''package android.webkit;
public class MimeTypeMap {public static MimeTypeMap getSingleton(){return new MimeTypeMap();}
 public String getExtensionFromMimeType(String t){return "image/png".equals(t)?"png":null;} }''',
}

HARNESS = r'''package dev.slint.android;
import android.content.*;
import android.net.Uri;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

class SlintAndroidJavaHelper {
 static final List<Event> events = new CopyOnWriteArrayList<>();
 static volatile CountDownLatch done = new CountDownLatch(1);
 static void pasted(long id,int state,String path) {
  events.add(new Event(id,state,path));
  if(state==2) done.countDown();
 }
 static final class Event { final long id; final int state; final String path;
  Event(long i,int s,String p){id=i;state=s;path=p;} }
}
public class PasteTest {
 static final byte[] DATA = new byte[]{(byte)137,80,78,71,13,10,26,10,12,24,48};
 static final Uri URI=Uri.parse("content://keyboard/first-image");
 static class Provider extends ContentResolver {
  AtomicInteger opens=new AtomicInteger(),closed=new AtomicInteger();
  CountDownLatch entered=new CountDownLatch(1),gate=new CountDownLatch(1);
  String mode;
  Provider(String value){mode=value;}
  public InputStream openInputStream(Uri u) throws IOException {
   int attempt=opens.incrementAndGet();
   if(mode.equals("denied") || (mode.equals("transient") && attempt==1)) throw new SecurityException();
   if(mode.equals("duplicate")) {
    entered.countDown();
    try {if(!gate.await(2,TimeUnit.SECONDS))throw new IOException("gate timeout");}
    catch(InterruptedException e){throw new IOException(e);}
   }
   if(mode.equals("partial") && attempt==1) return new InputStream(){int read;
    public int read() throws IOException {if(read++>2)throw new IOException("provider not ready");return 1;}
    public void close(){closed.incrementAndGet();} };
   return new ByteArrayInputStream(DATA) {public void close() throws IOException {closed.incrementAndGet();super.close();}};
  }
 }
 static class App extends Context {
  final File directory; final Provider provider;
  App(File d,Provider p){directory=d;provider=p;}
  public ContentResolver getContentResolver(){return provider;} public File getFilesDir(){return directory;}
 }
 static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
 static void waitDone() throws Exception {check(SlintAndroidJavaHelper.done.await(3,TimeUnit.SECONDS),"bounded paste completion");}
 static void states() {
  List<SlintAndroidJavaHelper.Event> e=SlintAndroidJavaHelper.events;
  check(e.size()==3,"one begin/file/end only: "+e.size());
  check(e.get(0).state==0 && e.get(1).state==1 && e.get(2).state==2,"event order");
  check(e.get(0).id==e.get(1).id && e.get(1).id==e.get(2).id,"same paste ID");
 }
 public static void main(String[] args) throws Exception {
  String mode=args[0]; File directory=new File(args[1]); directory.mkdirs();
  Provider provider=new Provider(mode); App app=new App(directory,provider); AtomicInteger releases=new AtomicInteger();
  if(mode.equals("clip")) {
   List<Uri> result=PastedFiles.of(app,new ClipData(URI,URI,null,Uri.parse("file:///outside"),Uri.parse("content://two")));
   check(result.size()==2,"clipboard URI dedup and content-only"); return;
  }
  if(mode.equals("failed")) {PastedFiles.failed();waitDone();states();check(SlintAndroidJavaHelper.events.get(1).path.isEmpty(),"failure is visible");return;}
  PastedFiles.take(app,Collections.singletonList(URI),()->{
   if(!mode.equals("denied"))check(provider.closed.get()>0,"permission retained until read stream closed");
   releases.incrementAndGet();if(mode.equals("release"))throw new SecurityException();
  });
  if(mode.equals("duplicate")) {
   check(provider.entered.await(1,TimeUnit.SECONDS),"first copy started");
   PastedFiles.take(app,Collections.singletonList(URI),releases::incrementAndGet);
   check(provider.opens.get()==1,"duplicate cannot open a second stream");
   provider.gate.countDown();
  }
  waitDone();states();
  check(releases.get()==(mode.equals("duplicate")?2:1),"every grant released exactly once");
  String result=SlintAndroidJavaHelper.events.get(1).path;
  if(mode.equals("denied")) {
   check(provider.opens.get()==2,"one bounded retry only");check(result.isEmpty(),"one failure event");
   check(new File(directory,"native-picker").list().length==0,"failed folders cleaned");
  } else {
   check(Arrays.equals(DATA,Files.readAllBytes(new File(result).toPath())),"complete bytes only");
   check(result.endsWith(".png"),"image retained as image even without provider metadata");
   check(new File(directory,"native-picker").list().length==1,"partial attempt removed");
   check(provider.opens.get()==((mode.equals("transient")||mode.equals("partial"))?2:1),"expected attempt count");
  }
  if(mode.equals("release")) {
   long before=SlintAndroidJavaHelper.events.get(0).id;
   SlintAndroidJavaHelper.events.clear();SlintAndroidJavaHelper.done=new CountDownLatch(1);
   PastedFiles.take(app,Collections.singletonList(URI),releases::incrementAndGet);
   waitDone();states();check(SlintAndroidJavaHelper.events.get(0).id>before,"new paste has unique ID after grant release failure");
  }
 }
}
'''


class PasteContractTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.javac = str(JDK / ('javac.exe' if os.name == 'nt' else 'javac'))
        cls.java = str(JDK / ('java.exe' if os.name == 'nt' else 'java'))
        if not Path(cls.javac).is_file():
            cls.javac, cls.java = shutil.which('javac'), shutil.which('java')
        if not cls.javac or not cls.java:
            raise RuntimeError('JDK required for paste provider regression tests')
        cls.temp = tempfile.TemporaryDirectory(prefix='claudex-paste-tests-')
        cls.directory = Path(cls.temp.name)
        for relative, source in STUBS.items():
            target = cls.directory / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(source, encoding='utf-8')
        source = JAVA.read_text('utf-8')
        pasted = source.split('final class PastedFiles {', 1)[1].split('\nclass SlintInputView', 1)[0]
        (cls.directory / 'PastedFiles.java').write_text(
            'package dev.slint.android; import android.content.*;\nfinal class PastedFiles {' + pasted, encoding='utf-8')
        (cls.directory / 'PasteTest.java').write_text(HARNESS, encoding='utf-8')
        subprocess.run([cls.javac, '-encoding', 'UTF-8', '--release', '8', '-d', str(cls.directory),
                        *map(str, cls.directory.rglob('*.java'))], check=True, capture_output=True, text=True, timeout=25)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def run_case(self, name):
        result = subprocess.run([self.java, '-cp', str(self.directory), 'dev.slint.android.PasteTest', name,
                                 str(self.directory / name)], capture_output=True, text=True, timeout=8)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_first_read_not_ready_retries_with_grant_held(self): self.run_case('transient')
    def test_partial_read_is_cleaned_before_retry(self): self.run_case('partial')
    def test_permission_denied_is_one_visible_failure(self): self.run_case('denied')
    def test_duplicate_in_flight_copies_once_and_releases_all_grants(self): self.run_case('duplicate')
    def test_metadata_failure_does_not_prevent_read(self): self.run_case('metadata')
    def test_release_exception_cannot_leak_in_flight_claim(self): self.run_case('release')
    def test_clipboard_uri_deduplication(self): self.run_case('clip')
    def test_ime_request_permission_failure_is_reported(self): self.run_case('failed')

    def test_complete_android_helper_compiles_against_sdk(self):
        sdk = Path(os.environ.get('ANDROID_HOME') or Path(os.environ['LOCALAPPDATA']) / 'Android/Sdk')
        jars = sorted(sdk.glob('platforms/android-*/android.jar'))
        self.assertTrue(jars, 'Android SDK required for isolated JNI helper compile test')
        output = self.directory / 'helper-classes'
        output.mkdir(exist_ok=True)
        result = subprocess.run([self.javac, '-encoding', 'UTF-8', '--release', '8', '-classpath', str(jars[-1]),
                                 '-d', str(output), str(JAVA)], capture_output=True, text=True, timeout=25)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_java_jni_rust_and_bubble_share_paste_protocol(self):
        java = JAVA.read_text('utf-8')
        backend = (ROOT / 'native-ui/vendor/slint-android/javahelper.rs').read_text('utf-8')
        app = (ROOT / 'native-ui/src/lib.rs').read_text('utf-8')
        self.assertIn('native void pasted(long operation, int state, String path)', java)
        self.assertIn('sig = (operation: jlong, state: jint, path: JString)', backend)
        self.assertIn('PasteEvent::Started(operation)', backend)
        self.assertIn('PasteEvent::Finished(operation)', backend)
        self.assertIn('.insert(operation, (ui.get_selected_id(), ui.get_accepts_paste()))', app)
        self.assertIn('*id == ui.get_selected_id()', app)
        self.assertIn('ui.get_accepts_paste()', app)
        self.assertIn('let in_bubble = one_chat ||', app)
        self.assertEqual(app.count('::on_pasted('), 1)


if __name__ == '__main__':
    unittest.main()
