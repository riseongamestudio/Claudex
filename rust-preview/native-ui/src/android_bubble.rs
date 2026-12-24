use serde_json::{Value, json};
use std::time::Duration;

// The OS may create the embedded task before the Slint activity. Do not touch
// its event loop, current selection or draft from this independent JNI entry.
fn bubble_call(code: String, input: Value) -> Option<Value> {
    let id = input["thread"].as_str()?;
    if uuid::Uuid::parse_str(id).ok()?.to_string() != id {
        return None;
    }
    let action = input["action"].as_str()?;
    let mut body = json!({"thread":id,"action":action});
    let operation = || {
        let s = input["operation"].as_str()?;
        (uuid::Uuid::parse_str(s).ok()?.to_string() == s).then_some(s)
    };
    match action {
        "history" => {
            body["limit"] = json!(32);
            body["session"] = json!(true);
            if let Some(n) = input.get("before") {
                body["before"] = json!(n.as_u64()?);
            } else if let Some(n) = input.get("after") {
                body["after"] = json!(n.as_u64()?);
                if let Some(watch) = input.get("watch") {
                    let ids = watch.as_array()?;
                    if ids.len() > 32
                        || !ids.iter().all(|v| {
                            v.as_str()
                                .is_some_and(|id| !id.is_empty() && id.len() <= 512)
                        })
                    {
                        return None;
                    }
                    body["watch"] = watch.clone();
                }
            }
        }
        "state" | "questions" => (),
        "mark_read" => {
            let revision = &input["read_revision"];
            let generation = revision["generation"].as_str()?;
            if generation.is_empty() || generation.len() > 512 {
                return None;
            }
            body["read_revision"] = json!({
                "generation":generation,"position":revision["position"].as_u64()?
            });
        }
        "receipt" => body["operation"] = json!(operation()?),
        "send" => {
            let text = input["text"].as_str()?;
            if text.trim().is_empty() || text.contains('\0') || text.chars().count() > 32000 {
                return None;
            }
            body["operation"] = json!(operation()?);
            body["text"] = json!(text);
            body["epoch"] = json!(input["epoch"].as_str().filter(|e| !e.is_empty())?);
        }
        "answer" => {
            let sig = input["signature"].as_str()?;
            if sig.len() != 64 || !sig.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            body["signature"] = json!(sig);
            body["response"] = json!({"answers":input["response"]["answers"].as_object()?});
        }
        _ => return None,
    }
    let mut result = if matches!(action, "send" | "answer") {
        // A lost reply is not a failed send. The activity journals the operation
        // first and may read its receipt later. Never coalesce or replay writes.
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("claudex-bubble-write".into())
            .spawn(move || {
                let _ = tx.send(crate::remote::peer_request(&code, &body));
            })
            .ok()?;
        rx.recv_timeout(Duration::from_secs(18)).ok()?.ok()?
    } else {
        crate::remote::peer_request_bounded(&code, &body, Duration::from_secs(10)).ok()?
    };
    if action == "questions" && result["thread_id"] == id {
        result["thread"] = json!(id);
    }
    // The dedicated typed-answer RPC returns a scoped receipt without thread.
    if action == "answer" && result.get("thread").is_none() && result.is_object() {
        result["thread"] = json!(id);
    }
    if result["thread"] != id {
        return None;
    }
    if matches!(action, "send" | "receipt") && result["operation"] != input["operation"] {
        return None;
    }
    if action == "history" {
        for field in ["messages", "updates"] {
            let Some(batch) = result.get_mut(field).and_then(Value::as_array_mut) else {
                continue;
            };
            for row in batch {
                crate::display::prepare_bubble_row(row);
            }
        }
    }
    Some(result)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NativeBubbleBridge_request(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
    request: jni::objects::JString,
) -> jni::sys::jstring {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let code: String = env.get_string(&key).ok()?.into();
        let raw: String = env.get_string(&request).ok()?.into();
        let reply = bubble_call(code, serde_json::from_str(&raw).ok()?)?;
        Some(env.new_string(reply.to_string()).ok()?.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// Independent of Slint's activity/event loop: an Android bubble can exist
/// before the main activity. Only its application-owned files directory and
/// the encrypted current pairing identity are read from the supplied context.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NativeBubbleChatActivity_imagePath(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    context: jni::objects::JObject,
    key: jni::objects::JString,
    thread: jni::objects::JString,
    pos: jni::sys::jlong,
    index: jni::sys::jint,
) -> jni::sys::jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        use jni::objects::JString;
        let key: String = env.get_string(&key).ok()?.into();
        let thread: String = env.get_string(&thread).ok()?.into();
        if key.len() > 4096
            || pos < 0
            || !(0..256).contains(&index)
            || uuid::Uuid::parse_str(&thread).ok()?.to_string() != thread
        {
            return None;
        }
        peerlink::PairKey::new("com.riseon.cockdex", &key).ok()?;
        let application = env
            .call_method(
                &context,
                "getApplicationContext",
                "()Landroid/content/Context;",
                &[],
            )
            .ok()?
            .l()
            .ok()?;
        let saved = env
            .call_method(&application, "nativeSavedPeer", "()Ljava/lang/String;", &[])
            .ok()?
            .l()
            .ok()?;
        if saved.is_null() {
            return None;
        }
        let saved: String = env.get_string(&JString::from(saved)).ok()?.into();
        if saved != key {
            return None;
        }
        let files = env
            .call_method(&application, "getFilesDir", "()Ljava/io/File;", &[])
            .ok()?
            .l()
            .ok()?;
        let root = env
            .call_method(&files, "getCanonicalPath", "()Ljava/lang/String;", &[])
            .ok()?
            .l()
            .ok()?;
        let root: String = env.get_string(&JString::from(root)).ok()?.into();
        let root = std::path::PathBuf::from(root);
        if !root.is_absolute() {
            return None;
        }
        let path = crate::android_media::bubble_image_path(
            &root.join("media-cache"),
            &key,
            &thread,
            pos as u64,
            index as usize,
        )
        .ok()?;
        // An in-flight read must not leak a previous host's image after re-pair.
        let saved = env
            .call_method(&application, "nativeSavedPeer", "()Ljava/lang/String;", &[])
            .ok()?
            .l()
            .ok()?;
        if saved.is_null() {
            return None;
        }
        let saved: String = env.get_string(&JString::from(saved)).ok()?.into();
        if saved != key {
            return None;
        }
        Some(env.new_string(path.to_str()?).ok()?.into_raw())
    }))
    .ok()
    .flatten();
    if env.exception_check().unwrap_or(true) {
        let _ = env.exception_clear();
        return std::ptr::null_mut();
    }
    result.unwrap_or(std::ptr::null_mut())
}
