//! Calls that need no window: the notice's answers, and a bubble's requests.
use serde_json::{Value, json};
use std::time::Duration;

/// What a notice may ask: the waiting question, and its answer.
fn notice_call(code: String, input: Value) -> Option<Value> {
    let id = input["thread"].as_str()?;
    if uuid::Uuid::parse_str(id).ok()?.to_string() != id {
        return None;
    }
    let mut body = json!({"thread":id,"action":input["action"]});
    if input["action"] == "questions" {
        return crate::remote::peer_request_bounded(&code, &body, Duration::from_secs(10)).ok();
    }
    let sig = input["signature"].as_str()?;
    if input["action"] != "answer" || sig.len() != 64 || !sig.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    body["signature"] = json!(sig);
    body["response"] = json!({"answers":input["response"]["answers"].as_object()?});
    // A lost reply is not a failed answer, so it is never sent again. It is
    // waited for apart, because a write has no limit of its own.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(crate::remote::peer_request(&code, &body));
    });
    rx.recv_timeout(Duration::from_secs(18)).ok()?.ok()
}

fn text(
    mut env: jni::JNIEnv,
    key: jni::objects::JString,
    request: jni::objects::JString,
    reply: impl FnOnce(String, Value) -> Option<String>,
) -> jni::sys::jstring {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let code: String = env.get_string(&key).ok()?.into();
        let raw: String = env.get_string(&request).ok()?.into();
        let reply = reply(code, serde_json::from_str(&raw).ok()?)?;
        Some(env.new_string(reply).ok()?.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NativeBubbleBridge_request(
    env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
    request: jni::objects::JString,
) -> jni::sys::jstring {
    text(env, key, request, |code, input| {
        Some(notice_call(code, input)?.to_string())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NativeBubbleBridge_peer(
    env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
    request: jni::objects::JString,
) -> jni::sys::jstring {
    text(env, key, request, |code, body| {
        Some(match crate::remote::peer_request(&code, &body) {
            Ok(reply) => format!("0{reply}"),
            Err(error) => format!("1{error}"),
        })
    })
}

static SHOWN: std::sync::OnceLock<slint::Weak<crate::App>> = std::sync::OnceLock::new();

/// The bubble is before the person again.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NativeBubbleBridge_shown(
    _: jni::JNIEnv,
    _: jni::objects::JClass,
) {
    if let Some(ui) = SHOWN.get() {
        let _ = ui.upgrade_in_event_loop(|ui| ui.invoke_reread_draft());
    }
}

/// To the bubble of a chat, or without one to that of the list. This window
/// stays as it is. False where the phone brings none up.
pub fn open(app: &slint::android::AndroidApp, chat: Option<(&str, &str)>) -> bool {
    let chat = chat.map_or(String::new(), |(id, title)| {
        serde_json::json!({"id":id,"title":title}).to_string()
    });
    matches!(
        crate::android_upgrade::application_call(app, "openBubble", Some(&chat)),
        Ok(None)
    )
}

/// In a bubble's process, ask through the app's.
pub fn connect(ui: &crate::App, app: &slint::android::AndroidApp) {
    let _ = SHOWN.set(slint::ComponentHandle::as_weak(ui));
    let app = app.clone();
    crate::remote::ask_through(move |body| {
        let reply =
            crate::android_upgrade::application_call(&app, "bubblePeer", Some(&body.to_string()))
                .ok()
                .flatten()
                .unwrap_or_default();
        match reply.split_at_checked(1) {
            Some(("0", reply)) => serde_json::from_str(reply).map_err(|e| e.to_string()),
            Some((_, error)) => Err(error.into()),
            None => Err("Mất kết nối với Claudex".into()),
        }
    });
}
