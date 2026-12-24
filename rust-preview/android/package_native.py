"""Native Android builds include push by default. Offline previews use package_native_preview.py explicitly."""
from package_native_fcm import main

if __name__ == "__main__":
    main()
