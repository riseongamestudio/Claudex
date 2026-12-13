"""Run exact production gallery admission/completion methods against a real JVM executor.
No Gradle/APK build, device, provider, backend or live preferences are used.
"""
from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
source = (ROOT / 'android/app/src/main/java/com/riseon/cockdex/InlineImageGallery.java').read_text(encoding='utf-8')

def block(marker):
    start = source.index(marker)
    opening = source.index('{', start)
    depth, end = 1, opening + 1
    while depth:
        depth += (source[end] == '{') - (source[end] == '}')
        end += 1
    return source[start:end]

executor = re.search(r'private final ThreadPoolExecutor io=.*?;', source).group()
methods = '\n'.join(block(marker) for marker in (
    'private static final class Photo', 'private boolean current(',
    'private void loadVisiblePhotos()', 'private void retryThumbnailAdmissions(',
    'private boolean loadPhoto('))
program = r'''
package com.riseon.cockdex;
import java.io.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

public class ThumbnailQueueCheck {
 static final Thread UI=Thread.currentThread();
 static final List<ThumbnailQueueCheck> instances=new ArrayList<>();
 EXECUTOR
 final Activity activity=new Activity();
 final ArrayList<Photo> photos=new ArrayList<>();
 final ScrollView photoScroll=new ScrollView();final GridLayout grid=new GridLayout();
 volatile int generation=1;CancellationSignal query=new CancellationSignal();
 boolean open=true,morePages,loadingPage;
 ThumbnailQueueCheck(){instances.add(this);}
 boolean isOpen(){return open;}void loadNextPage(){throw new AssertionError("unexpected metadata page");}
 static class Uri {final String name;Uri(String n){name=n;}}
 static class FrameLayout {int top;FrameLayout(int t){top=t;}int getHeight(){return 40;}int getTop(){return top;}int getBottom(){return top+40;}}
 static class ImageView {Bitmap shown;void setImageDrawable(Object value){check(Thread.currentThread()==UI,"drawable on UI");shown=null;}void setImageBitmap(Bitmap value){check(Thread.currentThread()==UI,"bitmap on UI");shown=value;}}
 static class ScrollView {int getScrollY(){return 0;}int getHeight(){return 100;}}
 static class GridLayout {int getHeight(){return 1000;}}
 static class Size {Size(int w,int h){}}
 static class CancellationSignal {volatile boolean cancelled;boolean isCanceled(){return cancelled;}void cancel(){cancelled=true;}}
 static class Bitmap {boolean recycled;void recycle(){recycled=true;}}
 static class BitmapFactory {static class Options {boolean inJustDecodeBounds;int outWidth=1,outHeight=1,inSampleSize;}static Bitmap decodeStream(InputStream s,Object ignored,Options o){throw new AssertionError("unexpected legacy decoder");}}
 static class Build {static class VERSION {static int SDK_INT=29;}}
 static class Resolver {
  final CountDownLatch started=new CountDownLatch(1),release=new CountDownLatch(1);
  final List<String> decoded=Collections.synchronizedList(new ArrayList<>());
  final AtomicInteger uiDecodes=new AtomicInteger();boolean failTarget;
  Bitmap loadThumbnail(Uri uri,Size size,CancellationSignal cancellation)throws Exception{
   if(Thread.currentThread()==UI)uiDecodes.incrementAndGet();
   check(Thread.currentThread()!=UI,"provider decode must never run on UI");decoded.add(uri.name);
   if(uri.name.equals("block")){started.countDown();check(release.await(4,TimeUnit.SECONDS),"blocked decoder released");}
   if(failTarget&&uri.name.equals("target"))return null;
   return new Bitmap();
  }
  InputStream openInputStream(Uri uri){throw new AssertionError("unexpected legacy stream");}
 }
 static class Activity {
  final Resolver resolver=new Resolver();final ConcurrentLinkedQueue<Runnable> callbacks=new ConcurrentLinkedQueue<>();
  void runOnUiThread(Runnable callback){callbacks.add(callback);}boolean isDestroyed(){return false;}Resolver getContentResolver(){return resolver;}
 }
 METHODS
 static void check(boolean condition,String message){if(!condition)throw new AssertionError(message);}
 Photo photo(String name,int top){Photo p=new Photo(new Uri(name),new FrameLayout(top),new ImageView(),new ImageView(),32);photos.add(p);return p;}
 void enqueue(Photo photo){photo.wanted=true;photo.loading=true;check(loadPhoto(photo,generation,query),"admitted "+photo.uri.name);}
 Photo saturate()throws Exception{
  enqueue(photo("block",10000));check(activity.resolver.started.await(2,TimeUnit.SECONDS),"real worker entered decoder");
  for(int i=0;i<220;i++)enqueue(photo("queued"+i,10000));
  check(io.getQueue().size()==220,"production queue saturated");
  Photo target=photo("target",0);loadVisiblePhotos();
  check(!target.loading&&!target.loaded&&target.retryPending,"rejection leaves retryable photo");
  check(activity.resolver.decoded.equals(List.of("block")),"no rejected/UI decode");return target;
 }
 void drainUntil(java.util.function.BooleanSupplier done)throws Exception{
  long deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(3);
  while(System.nanoTime()<deadline){Runnable callback;while((callback=activity.callbacks.poll())!=null)callback.run();if(done.getAsBoolean())return;Thread.sleep(1);}
  throw new AssertionError("completion-driven retry did not settle");
 }
 static void saturatedRevisit()throws Exception{
  ThumbnailQueueCheck n=new ThumbnailQueueCheck();Photo target=n.saturate();
  target.cell.top=10000;n.loadVisiblePhotos();check(!target.retryPending&&!target.loading,"offscreen rejection cleared without decode");
  target.cell.top=0;n.loadVisiblePhotos();check(target.retryPending&&!target.loading,"revisit while full remains retryable");
  n.activity.resolver.release.countDown();n.drainUntil(()->target.loaded&&n.io.getQueue().isEmpty()&&n.io.getActiveCount()==0&&n.activity.callbacks.isEmpty());
  check(target.image.shown!=null&&!target.retryPending&&!target.loading,"visible target eventually painted");
  check(n.activity.resolver.decoded.equals(List.of("block","target")),"offscreen queued photos skipped, target decoded once");
  check(n.activity.resolver.uiDecodes.get()==0,"no caller-runs decode");
 }
 static void offscreenUntilRevisit()throws Exception{
  ThumbnailQueueCheck n=new ThumbnailQueueCheck();Photo target=n.saturate();
  target.cell.top=10000;n.loadVisiblePhotos();n.activity.resolver.release.countDown();
  n.drainUntil(()->n.io.getQueue().isEmpty()&&n.io.getActiveCount()==0&&n.activity.callbacks.isEmpty());
  check(!target.loaded&&!target.loading&&n.activity.resolver.decoded.equals(List.of("block")),"offscreen rejected photo not decoded by capacity callbacks");
  target.cell.top=0;n.loadVisiblePhotos();n.drainUntil(()->target.loaded);
  check(n.activity.resolver.decoded.equals(List.of("block","target")),"later revisit loads exact photo");
 }
 static void generationFence()throws Exception{
  ThumbnailQueueCheck n=new ThumbnailQueueCheck();Photo stale=n.saturate();
  // Same lifecycle order as refresh/close: generation, cancellation, queue clear, photo replacement.
  n.generation++;n.query.cancel();n.io.getQueue().clear();n.photos.clear();n.open=false;
  n.activity.resolver.release.countDown();n.drainUntil(()->n.io.getActiveCount()==0&&n.activity.callbacks.isEmpty());
  check(n.activity.resolver.decoded.equals(List.of("block")),"old completion cannot retry stale generation");
  check(!stale.loaded,"stale rejected photo not painted");
  n.open=true;n.query=new CancellationSignal();Photo fresh=n.photo("fresh",0);n.loadVisiblePhotos();n.drainUntil(()->fresh.loaded);
  check(n.activity.resolver.decoded.equals(List.of("block","fresh")),"new gallery generation loads independently");
  n.open=false;n.generation++;n.io.shutdownNow();Photo closed=n.photo("closed",0);closed.wanted=true;closed.loading=true;
  check(!n.loadPhoto(closed,n.generation,n.query)&&!closed.loading&&!closed.retryPending,"closed executor rejection cannot leave loading or retry");
 }
 static void failedDecodeDoesNotLoop()throws Exception{
  ThumbnailQueueCheck n=new ThumbnailQueueCheck();Photo target=n.saturate();n.activity.resolver.failTarget=true;n.activity.resolver.release.countDown();
  n.drainUntil(()->n.io.getQueue().isEmpty()&&n.io.getActiveCount()==0&&n.activity.callbacks.isEmpty());
  check(!target.loaded&&!target.loading&&!target.retryPending,"provider failure is settled, not an admission retry");
  check(n.activity.resolver.decoded.equals(List.of("block","target")),"failed decode not automatically requeued");
 }
 public static void main(String[] args)throws Exception{
  try{saturatedRevisit();offscreenUntilRevisit();generationFence();failedDecodeDoesNotLoop();
   System.out.println("PASS actual gallery JVM methods: 220-job saturation/rejection, completion retry, offscreen/revisit, generation/cancel/close, failed-decode no loop, worker-only decode");
  }finally{for(ThumbnailQueueCheck n:instances){n.activity.resolver.release.countDown();n.io.shutdownNow();check(n.io.awaitTermination(2,TimeUnit.SECONDS),"worker terminated");}}
 }
}
'''.replace('EXECUTOR', executor).replace('METHODS', methods)

javac = shutil.which('javac') or str(Path(os.environ.get('JAVA_HOME', 'C:/Program Files/Android/Android Studio/jbr')) / 'bin/javac.exe')
java = str(Path(javac).with_name('java.exe' if os.name == 'nt' else 'java'))
with tempfile.TemporaryDirectory(prefix='cockdex-thumbnail-queue-') as directory:
    fixture = Path(directory) / 'ThumbnailQueueCheck.java'
    fixture.write_text(program, encoding='utf-8')
    subprocess.run([javac, '-encoding', 'UTF-8', '-d', directory, str(fixture)], check=True, timeout=25)
    subprocess.run([java, '-cp', directory, 'com.riseon.cockdex.ThumbnailQueueCheck'], check=True, timeout=20)

assert 'CallerRunsPolicy' not in source and 'DiscardPolicy' not in source
assert 'io.getQueue().clear()' in block('void refresh()')
assert 'io.getQueue().clear()' in block('private void closeWithReason(')
assert 'io.shutdownNow()' in block('void destroy()')
