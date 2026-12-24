use jni::{
    JavaVM,
    objects::{JObject, JString, JValue},
};

const ERROR: &str = "Không đọc hoặc lưu được ghép nối bảo mật";

pub(crate) fn application_call(
    app: &slint::android::AndroidApp,
    method: &str,
    code: Option<&str>,
) -> Result<Option<String>, String> {
    // The activity reference is borrowed from android-activity and never freed here.
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr() as *mut _).map_err(|_| ERROR)?;
        let mut env = vm.attach_current_thread().map_err(|_| ERROR)?;
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        let result = (|| -> Result<Option<String>, jni::errors::Error> {
            let application = env
                .call_method(
                    &activity,
                    "getApplication",
                    "()Landroid/app/Application;",
                    &[],
                )?
                .l()?;
            let value = if let Some(code) = code {
                let argument: JObject = env.new_string(code)?.into();
                env.call_method(
                    &application,
                    method,
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&argument)],
                )?
                .l()?
            } else {
                env.call_method(&application, method, "()Ljava/lang/String;", &[])?
                    .l()?
            };
            if value.is_null() {
                return Ok(None);
            }
            let text = JString::from(value);
            let code: String = env.get_string(&text)?.into();
            Ok(Some(code))
        })();
        if env.exception_check().unwrap_or(true) {
            let _ = env.exception_clear();
            return Err(ERROR.into());
        }
        result.map_err(|_| ERROR.into())
    }
}

pub fn save_peer(app: &slint::android::AndroidApp, code: &str) -> Result<(), String> {
    peerlink::PairKey::new("com.riseon.cockdex", code).map_err(|_| ERROR)?;
    if application_call(app, "saveNativePeer", Some(code))?.as_deref() != Some(code) {
        return Err(ERROR.into());
    }
    Ok(())
}

pub fn saved_peer(app: &slint::android::AndroidApp) -> Result<Option<String>, String> {
    let plaintext = app
        .internal_data_path()
        .map(|p| p.join("cockdex-pairing-key.txt"));
    if let Some(code) = application_call(app, "nativeSavedPeer", None)? {
        peerlink::PairKey::new("com.riseon.cockdex", &code).map_err(|_| ERROR)?;
        // Successful encrypted readback precedes deleting any interrupted migration.
        if let Some(path) = plaintext.as_ref() {
            remove_plaintext(path)?;
        }
        return Ok(Some(code));
    }
    let native = if let Some(path) = plaintext.as_ref() {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() && meta.len() <= 4096 => Some(
                std::fs::read_to_string(path)
                    .map_err(|_| ERROR)?
                    .trim()
                    .to_owned(),
            ),
            Ok(_) => return Err(ERROR.into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(ERROR.into()),
        }
    } else {
        None
    };
    let code = match native {
        Some(code) => Some(code),
        None => application_call(app, "savedPeer", None)?,
    };
    let Some(code) = code else { return Ok(None) };
    save_peer(app, &code)?;
    // Verify an independent encrypted read before deleting the source. Legacy
    // encrypted preferences and their AndroidKeyStore alias stay untouched.
    if application_call(app, "nativeSavedPeer", None)?.as_deref() != Some(code.as_str()) {
        return Err(ERROR.into());
    }
    if let Some(path) = plaintext {
        remove_plaintext(&path)?;
    }
    Ok(Some(code))
}

fn remove_plaintext(path: &std::path::Path) -> Result<(), String> {
    // The old atomic writer also used this one exact sibling temporary file.
    for candidate in [path.to_owned(), path.with_extension("tmp")] {
        match std::fs::remove_file(candidate) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(ERROR.into()),
        }
    }
    Ok(())
}
