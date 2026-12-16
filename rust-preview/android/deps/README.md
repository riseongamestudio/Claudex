# Offline QR dependency

`zxing-core-3.5.4.jar` is the unmodified `com.google.zxing:core:3.5.4` artifact
from Maven Central, not a downloaded scanner app or a cloud service.

- Artifact: https://repo.maven.apache.org/maven2/com/google/zxing/core/3.5.4/core-3.5.4.jar
- SHA-256 pinned by `android/build.py`: `71de5d89341b5fcf5dd89da7f44e84d825d0e084cdf3ec77c9abe26b0f0ceb13`
- Exact size: 610,364 bytes.
- Maven Central published SHA-1, verified against the downloaded JAR:
  `955fcd6bcd0723ddfb8ee6ed502d5fdf0e9676a9` (`.jar.sha1` retained here).
- POM retained here with normalized trailing whitespace, verifying group `com.google.zxing`, artifact `core`,
  version `3.5.4`.
- Upstream tag: https://github.com/zxing/zxing/tree/zxing-3.5.4
- License: Apache-2.0. Exact upstream LICENSE is packaged in APK assets under
  `licenses/zxing-core-3.5.4-LICENSE.txt`; attribution is in `THIRD_PARTY_NOTICES.txt`.

Build packaging is entirely offline once these pinned inputs exist. It verifies
SHA-256 before javac or D8 runs. No camera frame, decoded pairing key, or request
is sent to a decoding service, logged, or written to a scanner file.
