"""Package the JNI core with the platform shell using installed SDK tools."""
import os,subprocess,zipfile,hashlib
from pathlib import Path
root=Path(__file__).resolve().parent
out=root/'out'
sdk=Path(os.environ.get('ANDROID_HOME') or Path(os.environ['LOCALAPPDATA'])/'Android/Sdk')
jdk=Path(os.environ.get('JAVA_HOME') or Path(os.environ['ProgramFiles'])/'Android/Android Studio/jbr')/'bin'
bt=sdk/'build-tools/36.1.0'
api=sdk/'platforms/android-36/android.jar'
keystore=Path.home()/'.android/debug.keystore'
src=root/'app/src/main'
def run(*args):
    subprocess.run(list(map(str,args)),check=True,cwd=root,creationflags=subprocess.CREATE_NO_WINDOW)
out.mkdir(exist_ok=True)
classes=out/'classes'
classes.mkdir(exist_ok=True)
run(jdk/'javac.exe','-encoding','UTF-8','-source','8','-target','8','-classpath',api,'-d',classes,*list((src/'java').rglob('*.java')))
run(jdk/'java.exe','-Xmx512m','-cp',bt/'lib/d8.jar','com.android.tools.r8.D8','--lib',api,'--min-api','26','--output',out,*classes.rglob('*.class'))
run(bt/'aapt2.exe','link','-I',api,'--manifest',src/'AndroidManifest.xml','-A',src/'assets','--version-code','1','--version-name','0.1.0-preview','-o',out/'unsigned.apk')
with zipfile.ZipFile(out/'unsigned.apk','a',compression=zipfile.ZIP_DEFLATED) as z:
    z.write(out/'classes.dex','classes.dex')
    for abi in ['arm64-v8a','x86_64']:
        rel=abi+'/libcockdex_phone.so'
        z.write(root/'libs'/rel,'lib/'+rel)
run(bt/'zipalign.exe','-f','-P','16','4',out/'unsigned.apk',out/'aligned.apk')
apk=out/'Cockdex-Rust-debug.apk'
sign=[jdk/'java.exe','-jar',bt/'lib/apksigner.jar']
run(*sign,'sign','--ks',keystore,'--ks-key-alias','androiddebugkey','--ks-pass','pass:android','--out',apk,out/'aligned.apk')
run(*sign,'verify','--verbose',apk)
print('APK',apk.stat().st_size,hashlib.sha256(apk.read_bytes()).hexdigest())
