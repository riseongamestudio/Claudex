"""Build the standalone instrumentation, never included in the application."""
from pathlib import Path
import hashlib, os, subprocess as sp, sys, zipfile
root=Path(__file__).resolve().parent
out=Path(sys.argv[1]).resolve()
out.mkdir(parents=True,exist_ok=True)
sdk=Path(os.environ['LOCALAPPDATA'])/'Android/Sdk'
tools=sdk/'build-tools/36.1.0'
jdk=Path('C:/Program Files/Android/Android Studio/jbr/bin')
jar=sdk/'platforms/android-36/android.jar'
def run(*args):
    sp.run(list(map(str,args)),check=True,timeout=45,cwd=out)
(out/'classes').mkdir(exist_ok=True)
run(jdk/'javac.exe','-encoding','UTF-8','-source','8','-target','8','-classpath',jar,'-d','classes',root/'BubbleSmoke.java')
run(jdk/'java.exe','-cp',tools/'lib/d8.jar','com.android.tools.r8.D8','--min-api','26','--lib',jar,'--output',out,*sorted((out/'classes').rglob('*.class')))
run(tools/'aapt2.exe','link','-I',jar,'--manifest',root/'AndroidManifest.xml','-o','raw.apk')
with zipfile.ZipFile(out/'raw.apk','a') as apk: apk.write(out/'classes.dex','classes.dex')
run(tools/'zipalign.exe','-f','4','raw.apk','aligned.apk')
sign=(jdk/'java.exe','-jar',tools/'lib/apksigner.jar')
run(*sign,'sign','--ks',Path.home()/'.android/debug.keystore','--ks-key-alias','androiddebugkey','--ks-pass','pass:android','--key-pass','pass:android','--out','bubble-test.apk','aligned.apk')
run(*sign,'verify','--print-certs','bubble-test.apk')
print('QA APK',hashlib.sha256((out/'bubble-test.apk').read_bytes()).hexdigest())
