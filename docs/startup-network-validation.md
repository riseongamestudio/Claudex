# Startup feedback and network switching, 0.1.12

## Changes

- Tray Open immediately starts a small native loading window before spawning
  the optional WebView. The splash closes when the renderer announces its
  visible window. No WebView is kept running while the app sits in tray.
- Tray Exit hides the icon synchronously before the backend request. Cancelled
  exit or a failed action restores the icon. Backend busy protection remains.
- The page shows a startup spinner until its first state render, and a retry
  message if that first request fails or is slow.
- Android shows native loading/progress before the first page paint, plus a
  route retry after ten seconds. Setup keeps the paired PC accessible even
  without a new LAN discovery result.
- Authenticated tailnet aliases survive LAN/hotspot changes. A different server
  identity cannot inherit old routes. Cellular routing prefers tailnet and
  unreachable-page recovery tries alternate addresses before the failed origin.
- Foreground recovery retries with bounded backoff. Tailnet probes allow more
  time than LAN probes. Every candidate must still prove the paired identity
  before receiving an authentication cookie. Notification replies still issue
  only one POST after selecting a proven route.
- The server's standalone connection-info fallback preserves HTTP for a
  non-443 configured proxy. The ordinary running discovery publisher already
  preserved that scheme; this is not proof of the user's hotspot root cause.

## Verification

- Java route checks passed: retained stable aliases after hotspot switch,
  Wi-Fi/cellular ordering, failed-current fallback, current-origin fallback,
  pairing isolation, invalid/loopback exclusion, deadlines and backoff cap.
- Windows launcher checks passed, including ordering of immediate feedback
  before renderer creation and icon hiding before backend shutdown, plus icon
  restoration when exit is cancelled.
- Native feedback was rendered on Windows in 14 ms, without loading WebView;
  its thread closed cleanly.
- Existing chat shell, external-control UI, discovery, pairing/HMAC and
  notification-action checks passed. Final packaged backend smoke passed.
- Android release 0.1.12/versionCode 13 compiled successfully with the existing
  signing configuration. Initial mDNS discovery found no Android debug service;
  the supplied updated endpoint 100.104.79.103:38137 subsequently connected.
  adb install -r succeeded on OPPO CPH2121, and package readback confirmed
  versionCode=13/versionName=0.1.12. Existing pairing and the eight-session
  overview were preserved.
- Windows 0.1.12 was safely installed after the backend's busy condition cleared.
  Its installed executable hash matched the final build. Local authentication
  and push_diagnostics.available=true were verified after restart.
- The signed Android artifact is staged at `work/Cockdex-0.1.12.apk`; its DEX
  contains ConnectionRoutes, foreground retry and native loading feedback.
  SHA256: 4cb184f93a1b52bb0cdbd947c8d7147f62b6d8146ae89d50232a1a6ba38a0988.
- Real OPPO UI tests passed within an orchestrated device-control run: tapping
  the synthetic choice returned `Claudex 0.1.12 OK`; Android RemoteInput returned
  `Claudex OK`. Each answer was compared with the exact result of its original
  waiting MCP call. These are not chat-message substitutions. Fixtures are
  `work/qa-on-oppo.py` and the credential-free result JSON files in `work/`.
- The installed app loaded the explicit .ts.net URL through Tailscale. Selecting
  a closed localhost origin then automatically recovered to the authenticated
  LAN alias. The device was left on the valid Tailscale PC URL. Readback is in
  `work/oppo-route-runtime.json`; screenshot in `work/oppo-routes-ready.png`.

## Limits

The user no longer has the hotspot topology available. The network-switch
regression is verified at the routing-policy level and with installed-app
tailnet/dead-origin recovery; the original physical hotspot failure has not
been reproduced. Quick choices and inline text were tested through the supported
Claudex human-input MCP transport. This does not establish live support for an
older owner Relay's read-only Desktop async-question transport; the previously
deferred owner restart was not performed here.

## Android 0.1.13 installed follow-up

- OPPO was updated in place to versionCode 14/versionName 0.1.13 with the
  existing signing key. Final APK SHA256:
  f75b8b86df914f26c620db8cb960b9429ce7d15c2892830f1ffcde0b41c7d5fa.
- Native loading feedback now starts before programmatic URL navigation; it
  does not wait for WebView's page-start callback. It is dismissed only after
  the matching origin has application content ready to paint. Stale navigation
  errors are ignored, and queued network preferences cannot immediately undo
  an explicit server selection. Failure/slow-load recovery remains available.
- A loopback HTTP fixture held its response for eight seconds via a scoped
  ADB reverse tunnel. The fixture confirmed receipt of HTTP. The OPPO screenshot
  and later accessibility dump both showed native loading feedback. The image
  was visually reviewed: spinner, connection text and paired-PC action visible.
  Evidence: `work/oppo-native-loading-fixture.png` and
  `work/oppo-loading-fixture-result.json`. The reverse tunnel was removed.
- The final route test edited the server URL directly after LAN discovery
  settled, rather than relying on moving controls. The explicit Tailscale URL
  loaded successfully; a deliberately dead current origin recovered to the
  authenticated LAN address. The app was returned to its valid paired PC.
  `work/oppo-route-runtime.json` reports PASS.
- The original physical hotspot topology was unavailable and remains outside
  this runtime claim. Notification choice and inline reply results above were
  verified against the waiting MCP tool, not inferred from notification removal.
