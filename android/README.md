# Claudex for Android

A small native Android shell for your self-hosted Claudex. The normal app screen has no browser address bar or tabs. It uses Android System WebView and the same desktop/mobile interface as the PC server.

## Connect

1. Run Claudex on your PC. When away from home, connect the PC and phone to the same Tailscale network.
2. Open the Android app on the same Wi-Fi. It searches for Claudex PCs for up to eight seconds; choose your PC and tap Connect. You can also enter a server URL such as `https://your-pc.your-tailnet.ts.net`.
3. Request pairing in Claudex and approve the phone on the PC once. The WebView keeps its authentication cookie. Later launches reopen the saved PC automatically.

After pairing, the app learns that PC's LAN and Tailscale addresses from its authenticated connection information. It prefers LAN on Wi-Fi and tries saved Tailscale addresses when away. Moving between these addresses does not require a new pairing code. If the LAN address changes, discovery can locate a candidate again, but the candidate must prove the paired PC's identity before receiving the authentication cookie.

Discovery works on the local network. Tailscale does not forward LAN mDNS discovery; a first-ever remote connection needs a known server address. Pairing once over LAN saves the advertised Tailscale address for later remote use.

Long-press the launcher icon and choose **Máy chủ** to change the server. The PC and server must remain running.

On Android 13 and later, Claudex requests notification permission on first launch if needed. After pairing, Claudex registers for Firebase Cloud Messaging (FCM). Check registration or turn off alerts in **Cài đặt → Thông báo câu hỏi và yêu cầu duyệt**. A notification opens the matching chat and request. The phone needs to reach the paired PC when opening the request.

Optional setup link for a future QR flow:

```text
cockdex://connect?url=https%3A%2F%2Fyour-pc.your-tailnet.ts.net
```

Opening that link pre-fills setup; the user still taps Connect. One-time query/fragment values are not saved as the server address. The web interface can link to `cockdex://settings` to open native server setup after a user tap.

## Build

Requirements: JDK 17 or newer, Android SDK platform 36 and Build Tools 35.0.0. Push notifications use the Firebase Messaging Android SDK.

Set `ANDROID_HOME` to the SDK directory or create ignored `local.properties` with `sdk.dir=...`, then run:

```powershell
.\gradlew.bat --no-daemon :app:assembleDebug :app:lintDebug
```

Outputs: `app/build/outputs/apk/debug/app-debug.apk` and `app/build/reports/lint-results-debug.html`.

For push delivery, place this project's Android SDK configuration in the ignored
`app/google-services.json` file. The PC uses a service account in the `cockdex-riseon`
Firebase project with permission to send FCM messages. Set `COCKDEX_FCM_CREDENTIALS`
to the private service account JSON outside the repository. Claudex validates the
device registration with FCM. A push includes the chat title, a bounded question or
approval preview, opaque request identifiers, and up to three compatible quick
choices. It does not contain cookies, pairing secrets, or raw approval responses.
Notifications hide their detail on the lock screen. Tapping the notification opens
the exact request in Claudex; its quick choices validate the live request with the
paired PC before submitting. A submitted choice stays marked as waiting until
Codex confirms it; uncertain submissions are not automatically retried.

During the migration from the old `cockdex` Firebase project, Windows can also
read `fcm-service-account.cockdex-legacy.json` from its private data directory.
This keeps notifications working for phones that have not installed the new APK
yet. Only an explicit FCM sender mismatch permits a try on the other project;
network failures and uncertain deliveries are never retried across projects.
Keep the old project until the remaining old phones have been updated.

Release signing is optional for source builds. Put the following in an **untracked private file outside the repository** and set `COCKPIT_SIGNING_PROPERTIES` to its absolute path:

```properties
storeFile=C:/private/cockpit-release.jks
storePassword=your-private-password
keyAlias=cockpit
keyPassword=your-private-password
```

Then build `:app:assembleRelease`. Reuse the same private key for updates. Without signing properties, the release output is unsigned. Never publish the keystore or signing properties.

## Connection policy

- Only explicit HTTP/HTTPS server URLs are accepted; embedded credentials are rejected.
- Discovery announcements do not establish trust. The PC's persistent installation ID and private connection proof key establish which saved addresses belong to the paired PC.
- Before transmitting the fixed Claudex authentication cookie to an alias, the app verifies a fresh HMAC challenge bound to the installation ID and exact origin. Other cookies are never copied. Authentication cookies remain HttpOnly and SameSite=Strict; HTTPS aliases also use Secure.
- Alias probes run off the UI thread with a two-second deadline per candidate, bounded saved addresses, no redirects, and no background discovery. The proof guards against stale addresses and impersonated discovery IDs; HTTPS/Tailscale still supplies transport protection.
- Top-level navigation stays inside the configured origin. User-tapped external HTTP/HTTPS links open an installed browser.
- Invalid TLS certificates are blocked; there is no bypass button.
- Cleartext HTTP is allowed for a user-configured local/Tailscale address. Prefer HTTPS through Tailscale Serve.
- No JavaScript-to-native command bridge, file/content URL access, camera, microphone, or location permission is exposed. Cookies are first-party only; app backup is disabled.
- The app pauses WebView work when backgrounded. Android receives request alerts via FCM.

Android 8.0+ (API 26) is supported. The app targets API 35. Runtime checks on a real device remain separate from successful compilation and lint.

Run the platform-independent URL, identity proof, notification preview and action
checks with `./verification/check.ps1` (PowerShell + JDK). The action checks use an
`org.json` runtime JAR from the Gradle cache, or accept its path via `-JsonJar`.
