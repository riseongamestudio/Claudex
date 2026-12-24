package com.riseon.cockdex.rust;

import android.app.Activity;
import android.content.Intent;

/** Starts the existing QR scanner only after an explicit native UI tap. */
public final class NativeQrBridge {
    private NativeQrBridge() {}

    public static void open(Activity activity) {
        if (activity == null || activity.isFinishing() || activity.isDestroyed()) return;
        activity.startActivity(new Intent(activity, QrScannerActivity.class)
                .putExtra("nativePairing", true));
    }

    static void returnToNative(Activity scanner) {
        scanner.startActivity(new Intent(scanner, android.app.NativeActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP));
        scanner.finish();
    }
}
