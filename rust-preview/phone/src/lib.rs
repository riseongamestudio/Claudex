use cockdex_sync::{Credential, client};
use jni::{
    JNIEnv,
    objects::{JClass, JString},
    sys::jstring,
};
use serde_json::{Value, json};

#[cfg(target_os = "android")]
static CONTEXT: std::sync::OnceLock<jni::objects::GlobalRef> = std::sync::OnceLock::new();
static ACTIVE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_rust_MainActivity_initRemote(
    env: JNIEnv,
    _: JClass,
    app: jni::objects::JObject,
) {
    static INIT: std::sync::Once = std::sync::Once::new();
    if let (Ok(vm), Ok(global)) = (env.get_java_vm(), env.new_global_ref(app)) {
        INIT.call_once(|| {
            let context = CONTEXT.get_or_init(|| global);
            // SAFETY: JVM outlives native library and the process-static GlobalRef owns the Application.
            unsafe {
                peerlink::install_android_jni_context(
                    vm.get_java_vm_pointer().cast(),
                    context.as_obj().as_raw().cast(),
                )
            }
        });
    }
}
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_rust_MainActivity_networkChanged(
    _: JNIEnv,
    _: JClass,
) {
    if let Some(key) = ACTIVE.lock().ok().and_then(|k| k.clone()) {
        let _ = std::thread::Builder::new()
            .name("network-change".into())
            .spawn(move || {
                let _ = remote_key(&key).and_then(|k| peerlink::network_change(&k));
            });
    }
}
fn remote_key(code: &str) -> peerlink::Result<peerlink::PairKey> {
    peerlink::PairKey::new("com.riseon.cockdex", code)
}
fn disconnect(code: &str) {
    let _ = remote_key(code).and_then(|k| peerlink::forget(&k));
}
fn route_label(route: peerlink::Route) -> &'static str {
    use peerlink::Route;
    match route {
        Route::Unknown => "unknown",
        Route::Loopback => "loopback",
        Route::PrivateIp => "private",
        Route::SharedIp => "shared",
        Route::OtherIp => "ip",
        Route::Relay => "relay",
    }
}

// Observed by this client, never supplied by the remote host.
fn with_route(mut value: Value, opened: &str, received: &str) -> Value {
    if let Some(obj) = value.as_object_mut() {
        obj.insert("_transport".into(), json!([opened, received]));
    }
    value
}

fn rpc(addr: &str, code: &str, body: &str) -> Result<Value, &'static str> {
    if addr == "auto" {
        #[cfg(target_os = "android")]
        if CONTEXT.get().is_none() {
            return Err("Chưa khởi tạo kết nối Android");
        }
        Credential::parse(code)?;
        let req: Value = serde_json::from_str(body).map_err(|_| "Yêu cầu không hợp lệ")?;
        if req["action"] == "__disconnect_remote" {
            if let Ok(mut k) = ACTIVE.lock() {
                if k.as_deref() == Some(code) {
                    *k = None;
                }
            }
            disconnect(code);
            return Ok(json!({}));
        }
        let previous = ACTIVE
            .lock()
            .map_err(|_| "Đang đổi mạng")?
            .replace(code.to_string());
        if let Some(old) = previous.filter(|k| k != code) {
            disconnect(&old);
        }
        return remote_key(code)
            .and_then(|k| peerlink::request_observed(&k, &req))
            .map(|(value, path)| {
                with_route(value, route_label(path.opened), route_label(path.received))
            })
            .map_err(
                |_| "Chưa xác nhận được kết nối từ xa. Kiểm tra biên nhận trước khi gửi lại.",
            );
    }
    let previous = ACTIVE.lock().map_err(|_| "Remote session busy")?.take();
    if let Some(old) = previous {
        disconnect(&old);
    }
    let addr = addr.parse().map_err(|_| "Địa chỉ máy tính không hợp lệ")?;
    let key = Credential::parse(code)?;
    let req = serde_json::from_str(body).map_err(|_| "Yêu cầu không hợp lệ")?;
    client(addr, &key, &req).map(|value| with_route(value, "socket", "socket"))
}
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_rust_MainActivity_call(
    mut env: JNIEnv,
    _: JClass,
    addr: JString,
    key: JString,
    req: JString,
) -> jstring {
    let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut read = |s: &JString| {
            env.get_string(s)
                .map(String::from)
                .map_err(|_| "Văn bản không hợp lệ")
        };
        rpc(&read(&addr)?, &read(&key)?, &read(&req)?)
    }))
    .unwrap_or(Err("Lỗi đồng bộ"))
    .unwrap_or_else(|e| json!({"error":e}));
    env.new_string(response.to_string())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

// Render the same Markdown dialect that the host indexes for search.
// Only this local native result is inserted as markup, never a wire field.
#[path = "../../src/markup.rs"]
#[allow(dead_code)]
mod markup;

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_rust_MainActivity_renderMarkdown(
    mut env: JNIEnv,
    _: JClass,
    text: JString,
) -> jstring {
    let html = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let source = String::from(env.get_string(&text).ok()?);
        Some(markup::phone_html(&source))
    }));
    match html {
        Ok(Some(s)) => env
            .new_string(s)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        _ => std::ptr::null_mut(),
    }
}
