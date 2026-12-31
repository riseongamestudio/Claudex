"""Build the side-by-side native debug APK without FCM or a signing profile."""
from package_native_fcm import main

if __name__ == "__main__":
    main(offline_preview=True)
