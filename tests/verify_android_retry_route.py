"""Execute exact production Retry/resume methods on a JVM with retained async callbacks.
No Gradle, Android/device, browser, server, or live preferences are used.
"""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
JAVA = ROOT / 'android/app/src/main/java/com/riseon/cockdex'
source = (JAVA / 'MainActivity.java').read_text(encoding='utf-8')

def method(marker):
    start = source.index(marker)
    body = source.index('{', start)
    end, depth = body + 1, 1
    while depth:
        depth += (source[end] == '{') - (source[end] == '}')
        end += 1
    return source[start:end]

methods = '\n'.join(method(marker) for marker in (
    'static String retryNavigationTarget(', 'private void rememberNavigation(',
    'private void retryNavigation()', 'private void prepareAddress('))
page_started = method('public void onPageStarted(')
page_started = 'void pageStarted(WebView view, String url) ' + page_started[page_started.index('{'):]
program = r'''
package com.riseon.cockdex;
import java.net.URI;
import java.util.*;
public class RetryNavigationCheck {
 boolean resumed=true; long navigationGeneration; final Paste nativeImagePaste=new Paste(); void cancelImagePicker(){}
 static class Paste {void cancel(){}}
 long addressGeneration; String preparedNavigationAddress,lastNavigationAddress;
 URI origin=ServerAddress.parse("http://pc:8765/"); WebView web=new WebView();
 final Prefs preferences=new Prefs(); final Connections connections=new Connections();
 static class Prefs {String saved="http://pc:8765/"; String getString(String key,String fallback){return saved;}}
 static class WebView {String url; final List<String> loads=new ArrayList<>();String getUrl(){return url;}void loadUrl(String value){url=value;loads.add(value);}}
 static class Connections {final List<Runnable> ready=new ArrayList<>();void prepareNavigation(String address,Runnable callback){ready.add(callback);}void recover(boolean network){}}
 void hideError(){} void showLoading(){} void showSetup(String address){throw new AssertionError("unexpected setup");}
 void ensureWeb(){if(web==null)web=new WebView();}
 METHODS
 static void eq(Object wanted,Object actual){if(!Objects.equals(wanted,actual))throw new AssertionError("expected "+wanted+" got "+actual);}
 public static void main(String[] args){
  String base="http://pc:8765/", route="#control=chat&request=opaque%2Fkey%26keep%3D1";
  eq(base+route,retryNavigationTarget(base,"http://pc:8765/other?token=never-copy"+route));
  eq(base+"#s=pending",retryNavigationTarget(base,base+"#s=pending",base+"#s=current"));
  eq(base,retryNavigationTarget(base,base,base+"#s=stale"));
  eq(base+"#s=kept",retryNavigationTarget(base,null,"about:blank",base+"#s=kept"));
  for(String foreign:new String[]{"http://other:8765/#s=leak","https://pc:8765/#s=leak","http://pc:8766/#s=leak","http://user@pc:8765/#s=leak","javascript:alert(1)"})
   eq(base,retryNavigationTarget(base,foreign));
  eq("https://PC/"+route,retryNavigationTarget("https://PC/","https://pc:443/"+route));
  RetryNavigationCheck n=new RetryNavigationCheck();n.web.url=base+route;n.retryNavigation();
  eq(base+route,n.preparedNavigationAddress);eq(0,n.web.loads.size());n.connections.ready.get(0).run();eq(base+route,n.web.loads.get(0));
  n.rememberNavigation(n.web,base+route);n.rememberNavigation(new WebView(),base+"#s=wrong");n.rememberNavigation(n.web,"http://other/#s=wrong");
  n.web=null;n.retryNavigation();eq(base+route,n.preparedNavigationAddress);n.connections.ready.get(1).run();eq(base+route,n.web.loads.get(0));
  n.prepareAddress(base+"#s=old");Runnable old=n.connections.ready.get(2);n.prepareAddress(base+"#s=new");old.run();eq(1,n.web.loads.size());n.connections.ready.get(3).run();eq(base+"#s=new",n.web.loads.get(1));
  n.prepareAddress(base+"#s=oldview");WebView oldView=n.web;n.web=new WebView();n.connections.ready.get(4).run();eq(2,oldView.loads.size());eq(0,n.web.loads.size());
  n.prepareAddress(base+"#s=changedorigin");n.origin=ServerAddress.parse("http://other/");n.connections.ready.get(5).run();eq(0,n.web.loads.size());
  n.origin=ServerAddress.parse(base);n.prepareAddress(base+"#s=paused");n.resumed=false;n.connections.ready.get(6).run();eq(0,n.web.loads.size());
  n.resumed=true;n.prepareAddress(base+"#s=oldgeneration");++n.addressGeneration;n.connections.ready.get(7).run();eq(0,n.web.loads.size());
  n.preferences.saved="http://other/";n.web.url=base+route;n.retryNavigation();eq("http://other/",n.preparedNavigationAddress);
  RetryNavigationCheck order=new RetryNavigationCheck();
  order.prepareAddress(base+"#s=A");order.connections.ready.get(0).run();
  order.prepareAddress(base+"#s=B");long newer=order.addressGeneration;
  order.pageStarted(order.web,base+"#s=A");
  eq(newer,order.addressGeneration);eq(base+"#s=B",order.preparedNavigationAddress);
  order.connections.ready.get(1).run();eq(base+"#s=B",order.web.loads.get(1));
  eq(2,order.web.loads.size());
  System.out.println("PASS Retry route: opaque fragment, pending/current/retained precedence, no cross-origin/query leakage, async generation/WebView/origin/pause fences");
 }
}
'''.replace('METHODS', methods + '\n' + page_started)
javac = shutil.which('javac') or str(Path(os.environ.get('JAVA_HOME', 'C:/Program Files/Android/Android Studio/jbr')) / 'bin/javac.exe')
java = str(Path(javac).with_name('java.exe' if os.name == 'nt' else 'java'))
with tempfile.TemporaryDirectory(prefix='cockdex-retry-route-') as directory:
    fixture=Path(directory)/'RetryNavigationCheck.java';fixture.write_text(program,encoding='utf-8')
    subprocess.run([javac,'-encoding','UTF-8','-d',directory,str(JAVA/'ServerAddress.java'),str(fixture)],check=True)
    subprocess.run([java,'-cp',directory,'com.riseon.cockdex.RetryNavigationCheck'],check=True)
# The renderer is captured before destruction; observed hash changes refresh the fallback.
assert source.index('rememberNavigation(view, view.getUrl());') < source.index('view.destroy();')
assert 'retry.setOnClickListener(view -> retryNavigation());' in source
assert 'rememberNavigation(view, url);' in method('public void doUpdateVisitedHistory(')
assert '++addressGeneration;' not in method('public void onPageStarted(')
