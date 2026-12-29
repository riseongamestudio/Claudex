"""Compile the Java sources alone, in seconds, before a build of minutes.

Uses the libraries Gradle already unpacked; without them it says so and passes,
as the real build still compiles everything."""
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from package_native_fcm import ANDROID, JAVA_SOURCES

GRADLE = Path.home() / '.gradle/caches/8.14.7/transforms'


def ids(sources):
    """A stand-in for the class made of the resources, with the names in use."""
    used = {}
    for source in sources:
        for kind, name in re.findall(r'(?<!android\.)\bR\.(\w+)\.(\w+)', source.read_text(encoding='utf-8')):
            used.setdefault(kind, set()).add(name)
    kinds = (f'public static class {kind} {{ public static int {", ".join(sorted(names))}; }}'
             for kind, names in used.items())
    return 'package com.riseon.cockdex; public class R { ' + ' '.join(kinds) + ' }'


def main():
    jars = list(GRADLE.glob('*/transformed/*/jars/classes.jar'))
    if not all(any(lib in str(jar) for jar in jars)
               for lib in ('firebase-messaging-', 'media3-ui-', 'media3-exoplayer-')):
        print('Java not checked: no unpacked libraries yet')
        return 0
    sdk = Path(os.environ.get('ANDROID_HOME') or Path(os.environ['LOCALAPPDATA']) / 'Android/Sdk')
    jdk = Path(os.environ.get('JAVA_HOME') or r'C:\Program Files\Android\Android Studio\jbr')
    platform = sorted(sdk.glob('platforms/android-3[5-9]*/android.jar'))[-1]
    if not (ANDROID / 'deps/zxing-core-3.5.4.jar').is_file():
        print('Java not checked: deps/zxing-core-3.5.4.jar is missing')
        return 0
    path = [platform, ANDROID / 'deps/zxing-core-3.5.4.jar', *jars]
    sources = [ANDROID / name for name in JAVA_SOURCES + ['NativePushService.java']]
    sources.append(ANDROID / 'tests/ConversationBrandTest.java')
    with tempfile.TemporaryDirectory() as out:
        options = Path(out) / 'options'
        quoted = os.pathsep.join(map(str, path)).replace('\\', '/')
        options.write_text(f'-classpath "{quoted}"', encoding='utf-8')
        (Path(out) / 'R.java').write_text(ids(sources), encoding='utf-8')
        # The controller ID belongs to the library's own R class (non-transitive R).
        media_ids = Path(out) / 'media3' / 'R.java'
        media_ids.parent.mkdir()
        media_ids.write_text('package androidx.media3.ui; public class R { '
                             'public static class id { public static int exo_controller; } }', encoding='utf-8')
        command = [jdk / 'bin/javac', '-nowarn', '-encoding', 'UTF-8', '--release', '17', '-d', out, f'@{options}']
        compiled = subprocess.run([*map(str, command), *map(str, sources),
                                   str(Path(out) / 'R.java'), str(media_ids)]).returncode
        if compiled:
            return compiled
        return subprocess.run([str(jdk / 'bin/java'), '-cp', os.pathsep.join([out,str(platform)]),
                               'com.riseon.cockdex.ConversationBrandTest']).returncode


if __name__ == '__main__':
    sys.exit(main())
