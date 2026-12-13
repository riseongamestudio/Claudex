# Cockdex 0.1.34

Original user-message history now counts and previews every admitted image,
including image13 and later. The shared message renderer no longer clips the
authoritative image count at12. File-only attachments remain complete.

A separate bounded reader admits original user-image records up to8MiB+64KiB,
so a valid photo batch above the ordinary2MiB record limit is not silently lost.
It accepts only complete, exact user-image records; ordinary records retain
their existing limit, and paths or remote image URLs are not loaded. Payload,
image-byte and exact-thread authorization checks remain in force. This removes
arbitrary image-count trimming; it does not imply unlimited bytes.

Older retained image counts are repaired from their exact indexed source lines.
Old caches that skipped oversized records are rebuilt once with a new history
version; stale search/context positions are rejected. This one-time rebuild can
cost time on a large conversation.

Android's inline gallery now handles thumbnail queue rejection explicitly.
A discarded admission no longer leaves a photo stuck loading forever; visible
rejected work becomes eligible when a worker completes, without decoding on
the UI thread or spinning on failed provider reads. Pairing and signing identity
are preserved. This does not claim a fix for the separately observed gray
WebView presentation or every OEM latency issue.

Windows and Android publish together for this release. Android versionCode is27.
Native helper032 is unchanged and still requires separate coordinated activation
and live feature readback. Optional CLI worker ingress remains disabled.
