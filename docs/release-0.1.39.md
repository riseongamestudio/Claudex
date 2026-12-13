# Cockdex 0.1.39

On Windows and mobile, the recent conversations heading now fits on one row
even when older sessions follow it. The earlier sessions keep their own label.

Android includes a workaround for blank content after opening or resuming
on Android 36 Ranchu emulators with Google WebView 159. The app checks the
WebView area in memory for two consecutive dark frames before switching that
view to software rendering. It never saves or transmits the samples. Physical
phones keep their normal rendering settings.

The Android update uses the existing signing certificate. Windows includes
the same APK and the existing Desktop relay. No Codex restart is required.
