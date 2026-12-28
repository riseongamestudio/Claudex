//! Android bridge for the shared native notification router.
//!
//! The router owns transition/de-duplication policy.  This module only turns
//! its opaque click token into a Java notification and persists the token map
//! long enough for a cold NativeActivity click to resolve safely.

use crate::native_notify::{NoticeKind, NotificationRouter, SessionState};
use serde_json::{Map, Value};
use slint::android::AndroidApp;
use std::path::PathBuf;

const TOKENS_FILE: &str = "cockdex-native-notice-tokens.json";

pub struct AndroidNotifications {
    app: AndroidApp,
    router: NotificationRouter,
    tokens: PathBuf,
    host: String,
}

impl AndroidNotifications {
    pub fn new(app: AndroidApp, enabled: bool) -> Self {
        let tokens = app
            .internal_data_path()
            .map(|path| path.join(TOKENS_FILE))
            .unwrap_or_else(|| PathBuf::from(TOKENS_FILE));
        Self {
            app,
            router: NotificationRouter::new(enabled),
            tokens,
            host: String::new(),
        }
    }

    pub fn reset_host(&mut self, host: impl Into<String>) {
        let next = host.into();
        if self.host == next {
            return;
        }
        if self.host.is_empty() {
            self.host = next;
            return;
        }
        self.host = next;
        let enabled = self.router.enabled();
        self.router = NotificationRouter::new(enabled);
        let _ = std::fs::remove_file(&self.tokens);
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.router.enabled() != enabled {
            self.router = NotificationRouter::new(enabled);
            let _ = std::fs::remove_file(&self.tokens);
        }
    }

    pub fn request_permission(&self) {
        let _ = call_java_request_permission(&self.app);
    }

    /// Resolve an application click first; the intent extra is only a fallback
    /// for a cold start. The returned session id is consumed once by caller.
    pub fn consume_click(&mut self, intent_token: Option<String>) -> Option<String> {
        let internal = call_java_consume_click(&self.app).ok();
        if let Some(id) = internal.as_deref().and_then(|v| v.strip_prefix("feed:")) {
            return uuid::Uuid::parse_str(id).ok().map(|u| u.to_string());
        }
        let token = internal
            .filter(|value| !value.trim().is_empty())
            .or(intent_token)
            .filter(|value| value.len() <= 512)?;
        // NativeActivity is exported. Only the private Java mailbox above
        // may supply a feed id. Intent extras must match a stored token.
        if let Some(session) = self.router.click(&token) {
            let _ = remove_token(&self.tokens, &token);
            return Some(session);
        }
        take_token(&self.tokens, &token)
    }

    /// Observe only the final, host-merged inventory. The first inventory
    /// seeds the router and emits no notification.
    pub fn observe_final(&mut self, sessions: &[crate::Session]) {
        let rows = session_states(sessions);
        if !self.host.is_empty() {
            cache_notice_sources(&self.app, &self.host, sessions);
        }
        let sources = notice_sources(&self.app, -1).unwrap_or(0);
        if self.host.is_empty() || !self.router.enabled() {
            if !self.host.is_empty() {
                let _ = self.router.observe(rows.iter().cloned());
            }
            return;
        }
        for request in self.router.observe(rows.iter().cloned()) {
            let Some(session_id) = self.router.click(&request.token) else {
                continue;
            };
            // Observe every source before filtering, so enabling one cannot
            // replay transitions that occurred while it was excluded.
            let source = sessions
                .iter()
                .find(|row| row.id.as_str() == session_id)
                .map(|row| match row.kind.as_str() {
                    "Desktop" | "Claude" => 1,
                    "CLI" | "Claude CLI" => 2,
                    "Agent" => 4,
                    _ => 0,
                })
                .unwrap_or(0);
            let Some(row) = sessions.iter().find(|row| row.id.as_str() == session_id) else {
                continue;
            };
            // Losing the active flag on an errored turn is not a successful completion.
            if sources & source == 0
                || sources & request.kind.off() != 0
                || (request.kind == NoticeKind::TaskComplete && !row.failure.is_empty())
            {
                continue;
            }
            if persist_token(&self.tokens, &request.token, &session_id).is_err() {
                continue;
            }
            let question = request.kind == NoticeKind::Question;
            let title = sessions
                .iter()
                .find(|row| row.id.as_str() == session_id)
                .map(|row| row.title.as_str())
                .filter(|title| !title.trim().is_empty())
                .unwrap_or(&request.title);
            if call_java_notify(
                &self.app,
                &request.token,
                title,
                &request.body,
                question,
                row.updated_epoch,
            )
            .is_err()
            {
                let _ = remove_token(&self.tokens, &request.token);
            }
        }
    }
}

fn persist_token(path: &PathBuf, token: &str, session: &str) -> Result<(), String> {
    let mut map = load_tokens(path);
    map.insert(token.to_owned(), Value::String(session.to_owned()));
    if map.len() > 256 {
        let excess = map.len() - 256;
        let keys: Vec<String> = map.keys().take(excess).cloned().collect();
        for key in keys {
            map.remove(&key);
        }
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(
        &temporary,
        serde_json::to_vec(&Value::Object(map)).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(temporary, path).map_err(|e| e.to_string())
}

fn remove_token(path: &PathBuf, token: &str) -> Result<(), String> {
    let mut map = load_tokens(path);
    map.remove(token);
    let temporary = path.with_extension("json.tmp");
    std::fs::write(
        &temporary,
        serde_json::to_vec(&Value::Object(map)).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(temporary, path).map_err(|e| e.to_string())
}

fn take_token(path: &PathBuf, token: &str) -> Option<String> {
    let mut map = load_tokens(path);
    let session = map.remove(token)?.as_str().map(str::to_owned);
    let temporary = path.with_extension("json.tmp");
    if let Ok(encoded) = serde_json::to_vec(&Value::Object(map)) {
        let _ = std::fs::write(&temporary, encoded).and_then(|_| std::fs::rename(&temporary, path));
    }
    session
}

fn load_tokens(path: &PathBuf) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn with_application<F>(app: &AndroidApp, mut callback: F) -> Result<(), String>
where
    F: FnMut(
        &mut jni::JNIEnv<'_>,
        &jni::objects::JObject<'_>,
        &jni::objects::JObject<'_>,
    ) -> Result<(), String>,
{
    use jni::{JavaVM, objects::JObject};
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr() as *mut _).map_err(|e| e.to_string())?;
        let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        env.push_local_frame(16).map_err(|e| e.to_string())?;
        let result = (|| {
            let application = env
                .call_method(
                    &activity,
                    "getApplication",
                    "()Landroid/app/Application;",
                    &[],
                )
                .and_then(|value| value.l())
                .map_err(|e| e.to_string())?;
            callback(&mut env, &activity, &application)
        })();
        let _ = env.pop_local_frame(&JObject::null());
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
            return Err("Android notification Java exception".into());
        }
        result?;
    }
    Ok(())
}

pub fn clear_question(app: &AndroidApp, session: &str) {
    let _ = with_application(app, |env, _, application| {
        let id = env.new_string(session).map_err(|e| e.to_string())?;
        env.call_method(
            application,
            "clearQuestion",
            "(Ljava/lang/String;)V",
            &[jni::objects::JValue::Object(&jni::objects::JObject::from(
                id,
            ))],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    });
}

/// Java preferences are authoritative for foreground, feed and FCM notices.
/// -1 reads; 0..7 explicitly saves the user's source selection.
pub fn notice_sources(app: &AndroidApp, value: i32) -> Option<i32> {
    let mut result = None;
    with_application(app, |env, _, application| {
        result = Some(
            env.call_method(
                application,
                "noticeSources",
                "(I)I",
                &[jni::objects::JValue::Int(value)],
            )
            .and_then(|value| value.i())
            .map_err(|e| e.to_string())?
                & 63,
        );
        Ok(())
    })
    .ok()?;
    result
}

fn cache_notice_sources(app: &AndroidApp, owner: &str, sessions: &[crate::Session]) {
    crate::avatar::update_owners(sessions);
    let raw = serde_json::Value::Array(
        sessions
            .iter()
            .map(|row| serde_json::json!({"id":row.id.as_str(),"kind":row.kind.as_str(),"app_owner":crate::avatar::app_owner(&row.kind)}))
            .collect(),
    )
    .to_string();
    let _ = with_application(app, |env, _, application| {
        let owner = env.new_string(owner).map_err(|e| e.to_string())?;
        let raw = env.new_string(&raw).map_err(|e| e.to_string())?;
        env.call_method(
            application,
            "cacheNoticeSources",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[
                jni::objects::JValue::Object(&jni::objects::JObject::from(owner)),
                jni::objects::JValue::Object(&jni::objects::JObject::from(raw)),
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    });
}

pub fn bubble_preference(app: &AndroidApp) -> i32 {
    let mut preference = -3;
    let _ = with_application(app, |env, _, application| {
        preference = env
            .call_method(application, "getBubblePreference", "()I", &[])
            .and_then(|value| value.i())
            .map_err(|e| e.to_string())?;
        Ok(())
    });
    preference
}

pub fn open_bubble_settings(app: &AndroidApp) {
    let _ = with_application(app, |env, activity, application| {
        env.call_method(
            application,
            "openBubbleSettings",
            "(Landroid/app/Activity;)V",
            &[jni::objects::JValue::Object(activity)],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    });
}

fn call_java_notify(
    app: &AndroidApp,
    token: &str,
    title: &str,
    body: &str,
    question: bool,
    epoch: i32,
) -> Result<(), String> {
    use jni::objects::{JObject, JValue};
    with_application(app, |env, _, application| {
        let id = env.new_string(token).map_err(|e| e.to_string())?;
        let title = env.new_string(title).map_err(|e| e.to_string())?;
        let body = env.new_string(body).map_err(|e| e.to_string())?;
        env.call_method(
            application,
            "notifySession",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;ZI)V",
            &[
                JValue::Object(&JObject::from(id)),
                JValue::Object(&JObject::from(title)),
                JValue::Object(&JObject::from(body)),
                JValue::Bool(question as u8),
                JValue::Int(epoch),
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
}

fn call_java_request_permission(app: &AndroidApp) -> Result<(), String> {
    with_application(app, |env, activity, application| {
        use jni::objects::JValue;
        env.call_method(
            application,
            "requestNotifications",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(activity)],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
}

fn call_java_consume_click(app: &AndroidApp) -> Result<String, String> {
    use jni::objects::JString;
    let mut text = String::new();
    with_application(app, |env, _, application| {
        let value = env
            .call_method(
                application,
                "consumeNoticeThread",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        if !value.is_null() {
            text = env
                .get_string(&JString::from(value))
                .map_err(|e| e.to_string())?
                .into();
        }
        Ok(())
    })?;
    Ok(text)
}

fn session_states(rows: &[crate::Session]) -> Vec<SessionState> {
    rows.iter()
        .map(|row| SessionState {
            id: row.id.to_string(),
            active: row.active,
            pending: row.pending,
            updated_epoch: row.updated_epoch as i64,
            preview: None,
        })
        .collect()
}

pub fn feed_settings(app: &AndroidApp, master: i32, background: i32) -> Option<i32> {
    use jni::objects::JValue;
    let mut result = None;
    with_application(app, |env, activity, application| {
        result = Some(
            env.call_method(
                application,
                "feedSettings",
                "(Landroid/app/Activity;II)I",
                &[
                    JValue::Object(activity),
                    JValue::Int(master),
                    JValue::Int(background),
                ],
            )
            .and_then(|v| v.i())
            .map_err(|e| e.to_string())?,
        );
        Ok(())
    })
    .ok()?;
    result
}

/// ConnectivityManager hint for this app's already-cached paired endpoint.
/// Called on the Java route worker; never creates a client, forgets it or replays RPCs.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_ClaudexApplication_nativeNetworkChanged(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
) -> jni::sys::jboolean {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let code: String = env.get_string(&key).ok()?.into();
        if code.is_empty() || code.len() > 4096 {
            return None;
        }
        let pair = peerlink::PairKey::new("com.riseon.cockdex", code.trim()).ok()?;
        peerlink::network_change(&pair).ok()?;
        Some(1)
    }))
    .ok()
    .flatten()
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_ClaudexApplication_noticePreview(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
    session: jni::objects::JString,
    question: jni::sys::jboolean,
    epoch: jni::sys::jint,
) -> jni::sys::jstring {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
        let code:String=env.get_string(&key).ok()?.into();
        let thread:String=env.get_string(&session).ok()?.into();
        let question=question!=0;
        if epoch<=0 || uuid::Uuid::parse_str(&thread).is_err() {return None;}
        let response=crate::remote::peer_request_bounded(&code,&serde_json::json!({"action":"notice_preview","thread":thread,"question":question,"epoch":epoch}),std::time::Duration::from_millis(1600)).ok()?;
        if response["thread"]!=thread || response["question"]!=question || response["epoch"]!=epoch {return None;}
        // No words at all: the computer says that nothing was completed.
        let cut=(response["cut"]==true).then_some("");
        let text=response["body"].as_str().filter(|s|!s.is_empty() && s.len()<=1024).or(cut)?;
        Some(env.new_string(text).ok()?.into_raw())
    })).ok().flatten().unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NoticeService_poll(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
    cursor: jni::objects::JString,
) -> jni::sys::jstring {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let code: String = env.get_string(&key).ok()?.into();
        let cursor: String = env.get_string(&cursor).ok()?.into();
        let reply = crate::remote::peer_request_bounded(
            &code,
            &serde_json::json!({"action":"notices","cursor":cursor}),
            std::time::Duration::from_secs(10),
        )
        .ok()?;
        if !reply["events"].is_array() || !reply["cursor"].is_string() {
            return None;
        }
        Some(env.new_string(reply.to_string()).ok()?.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NativePushService_register(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
    token: jni::objects::JString,
    installation: jni::objects::JString,
    enabled: jni::sys::jboolean,
    widget: jni::sys::jboolean,
) -> jni::sys::jstring {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let code: String = env.get_string(&key).ok()?.into();
        let token: String = env.get_string(&token).ok()?.into();
        let installation: String = env.get_string(&installation).ok()?.into();
        let request = serde_json::json!({"action":"push_register","token":token,"installation":installation,"enabled":enabled != 0,"widget":widget != 0,"issued":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64});
        // A registration is a write. Never merge it with another opt-in/out.
        let (tx,rx)=std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new().name("claudex-push-register".into()).spawn(move || {
            let _=tx.send(crate::remote::peer_request(&code,&request));
        }).ok()?;
        let reply=rx.recv_timeout(std::time::Duration::from_secs(8)).ok()?.ok()?;
        Some(env.new_string(reply.to_string()).ok()?.into_raw())
    })).ok().flatten().unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NativePushService_fetch(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
    event: jni::objects::JString,
) -> jni::sys::jstring {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let code: String = env.get_string(&key).ok()?.into();
        let event: String = env.get_string(&event).ok()?.into();
        let reply = crate::remote::peer_request_bounded(
            &code,
            &serde_json::json!({"action":"push_event","event_id":event}),
            std::time::Duration::from_secs(8),
        )
        .ok()?;
        Some(env.new_string(reply.to_string()).ok()?.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// Background widget refresh. This is a read-only metrics request and shares
/// the same paired PeerLink route as the notice feed. It lets the widget stay
/// current while the NativeActivity is closed.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NoticeService_metrics(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    key: jni::objects::JString,
) -> jni::sys::jstring {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let code: String = env.get_string(&key).ok()?.into();
        let reply = crate::read_metrics(&code).ok()?;
        Some(env.new_string(reply.to_string()).ok()?.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}
