//! Android's private document picker bridge for the native Slint surface.
//!
//! `select` starts a non-exported Java activity which launches
//! `ACTION_OPEN_DOCUMENT` and copies the returned content into the app's
//! private files directory.  `poll` is intentionally non-blocking: `Ok(None)`
//! means that the system picker is still open.  Cancellation and copy/JNI
//! failures are returned as distinct errors (`"cancelled"` versus
//! `"document picker: ..."`).

use std::path::{Path, PathBuf};

use serde_json::Value;

const STATE_FILE: &str = "cockdex-document-picker.json";

fn state_path(app: &slint::android::AndroidApp) -> Result<PathBuf, String> {
    app.internal_data_path()
        .map(|path| path.join(STATE_FILE))
        .ok_or_else(|| "Android private files directory unavailable".to_owned())
}

fn write_pending(path: &Path) -> Result<(), String> {
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, br#"{"state":"pending"}"#)
        .map_err(|error| format!("cannot initialize document picker: {error}"))?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("cannot commit document picker state: {error}"));
    }
    Ok(())
}

fn start_activity(app: &slint::android::AndroidApp, photos: bool) -> Result<(), String> {
    use jni::{
        JavaVM,
        objects::{JObject, JValue},
    };

    // AndroidApp owns both pointers for the duration of android_main.  The
    // local JNI references are only used for this call and are never retained.
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr() as *mut _)
            .map_err(|error| format!("document picker JVM unavailable: {error}"))?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|error| format!("document picker JNI attach failed: {error}"))?;
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        // Do not use FindClass from this attached thread: Android may resolve
        // it through the system classloader instead of the app classloader.
        // setClassName uses the Activity's package/classloader explicitly.
        let intent = env
            .new_object("android/content/Intent", "()V", &[])
            .map_err(|error| format!("document picker intent unavailable: {error}"))?;
        let class_name = env
            .new_string("com.riseon.cockdex.rust.NativeDocumentPickerActivity")
            .map_err(|error| format!("document picker class name unavailable: {error}"))?;
        let class_name: JObject = class_name.into();
        env.call_method(
            &intent,
            "setClassName",
            "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&activity), JValue::Object(&class_name)],
        )
        .map_err(|error| format!("document picker intent class unavailable: {error}"))?;
        if photos {
            let mime = JObject::from(env.new_string("image/*").map_err(|e| e.to_string())?);
            env.call_method(
                &intent,
                "setType",
                "(Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&mime)],
            )
            .map_err(|e| e.to_string())?;
        }
        let result = env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        );
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
            return Err("document picker activity could not be started".to_owned());
        }
        result
            .map(|_| ())
            .map_err(|error| format!("document picker activity could not be started: {error}"))
    }
}

/// Open Android's system document picker. The result is consumed by `poll`.
pub fn select(app: &slint::android::AndroidApp, photos: bool) -> Result<(), String> {
    let path = state_path(app)?;
    write_pending(&path)?;
    if let Err(error) = start_activity(app, photos) {
        let _ = std::fs::write(
            &path,
            format!(
                r#"{{"state":"error","error":{}}}"#,
                serde_json::to_string(&error).unwrap_or_else(|_| "\"start failed\"".to_owned())
            ),
        );
        return Err(error);
    }
    Ok(())
}

fn private_file(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let candidate = PathBuf::from(raw);
    let canonical_root = root
        .canonicalize()
        .map_err(|error| format!("document picker private root unavailable: {error}"))?;
    let canonical_file = candidate
        .canonicalize()
        .map_err(|error| format!("selected document is unavailable: {error}"))?;
    if !canonical_file.starts_with(&canonical_root) || !canonical_file.is_file() {
        return Err("selected document is outside the private picker directory".to_owned());
    }
    Ok(canonical_file)
}

/// Return the copied private file, or a distinct cancellation/error result.
/// `Ok(None)` means that the system picker is still pending.
pub fn poll(app: &slint::android::AndroidApp) -> Result<Option<PathBuf>, String> {
    let path = state_path(app)?;
    let raw = match std::fs::read_to_string(&path) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read document picker state: {error}")),
    };
    let value: Value = serde_json::from_str(&raw)
        .map_err(|error| format!("invalid document picker state: {error}"))?;
    match value.get("state").and_then(Value::as_str) {
        Some("pending") => Ok(None),
        Some("cancelled") => {
            let _ = std::fs::remove_file(&path);
            Err("cancelled".to_owned())
        }
        Some("error") => {
            let detail = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown picker error");
            let _ = std::fs::remove_file(&path);
            Err(format!("document picker: {detail}"))
        }
        Some("selected") => {
            let root = path
                .parent()
                .ok_or_else(|| "Android private files directory unavailable".to_owned())?;
            let raw_path = value
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| "selected document path missing".to_owned())?;
            let selected = private_file(&root.join("native-picker"), raw_path);
            let _ = std::fs::remove_file(&path);
            selected.map(Some)
        }
        Some(other) => {
            let _ = std::fs::remove_file(&path);
            Err(format!("unknown document picker state: {other}"))
        }
        None => Err("document picker state missing".to_owned()),
    }
}
