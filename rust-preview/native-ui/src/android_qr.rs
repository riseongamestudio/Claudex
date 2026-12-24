//! JNI bridge for the explicit Android QR pairing action.

use slint::android::AndroidApp;

pub fn open(app: &AndroidApp) -> Result<(), String> {
    use jni::{
        JavaVM,
        objects::{JObject, JValue},
    };
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr() as *mut _).map_err(|e| e.to_string())?;
        let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
        env.push_local_frame(16).map_err(|e| e.to_string())?;
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        let result = env
            .call_method(
                &activity,
                "getApplication",
                "()Landroid/app/Application;",
                &[],
            )
            .and_then(|v| v.l())
            .and_then(|application| {
                env.call_method(
                    &application,
                    "openPairingScanner",
                    "(Landroid/app/Activity;)V",
                    &[JValue::Object(&activity)],
                )
            })
            .map_err(|e| e.to_string());
        let _ = env.pop_local_frame(&JObject::null());

        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
            return Err("Không mở được máy quét QR".into());
        }
        result?;
    }
    Ok(())
}

/// Consume the next validated native (43-char) or legacy (64-char) code.
pub fn consume(app: &AndroidApp) -> Option<String> {
    use jni::{
        JavaVM,
        objects::{JObject, JString},
    };
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr() as *mut _).ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        env.push_local_frame(16).ok()?;
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        let result = (|| {
            let application = env
                .call_method(
                    &activity,
                    "getApplication",
                    "()Landroid/app/Application;",
                    &[],
                )
                .ok()?
                .l()
                .ok()?;
            let value = env
                .call_method(
                    &application,
                    "consumePendingPairingCode",
                    "()Ljava/lang/String;",
                    &[],
                )
                .ok()?
                .l()
                .ok()?;
            if value.is_null() {
                return None;
            }
            let code: String = env.get_string(&JString::from(value)).ok()?.into();
            Some(
                ((code.len() == 43 || code.len() == 64)
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
                .then_some(code),
            )
        })();
        let _ = env.pop_local_frame(&JObject::null());
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
            return None;
        }
        result.flatten()
    }
}
