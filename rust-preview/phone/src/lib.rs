use cockdex_sync::{Credential, client};
use jni::{
    JNIEnv,
    objects::{JClass, JString},
    sys::jstring,
};
use serde_json::{Value, json};

/// Snapshot used by the opt-in Android native shell.
///
/// The existing chat surface remains WebView-backed.  This tiny JNI boundary
/// deliberately contains no Android UI code: it gives the native shell one
/// stable, Rust-owned state contract that can later be fed by the same relay
/// client as the chat surface.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_rust_NativeShellActivity_nativeShellSnapshot(
    env: JNIEnv,
    _: JClass,
) -> jstring {
    let value = json!({
        "surface": "native-shell",
        "title": "Cockdex",
        "status": "Sẵn sàng ghép nối",
        "pairing": "Ghép nối máy tính",
        "inbox": "Hộp thư",
        "native": true,
    });
    env.new_string(value.to_string())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[cfg(target_os = "android")]
static CONTEXT: std::sync::OnceLock<jni::objects::GlobalRef> = std::sync::OnceLock::new();
static ACTIVE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Read one bounded page for the opt-in native shell.  The shell deliberately
/// uses the same `history` RPC as the paired Web surface, so paging and
/// filtering have one source of truth and no local path is ever accepted.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_rust_NativeShellActivity_nativeShellHistory(
    mut env: JNIEnv,
    _: JClass,
    code: JString,
    thread: JString,
    before: jni::sys::jlong,
    limit: jni::sys::jint,
) -> jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let pair = String::from(
            env.get_string(&code)
                .map_err(|_| "Mã ghép nối không hợp lệ")?,
        );
        let id = String::from(env.get_string(&thread).map_err(|_| "Thiếu phiên")?);
        let mut request = json!({
            "action": "history",
            "thread": id,
            "limit": (limit as i64).clamp(1, 100),
        });
        if before >= 0 {
            request["before"] = json!(before);
        }
        rpc("auto", &pair, &request.to_string())
    }))
    .unwrap_or(Err("Lỗi đọc lịch sử"))
    .unwrap_or_else(|e| json!({"error":e}));
    env.new_string(result.to_string())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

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

fn read_only(req: &Value) -> bool {
    matches!(
        req["action"].as_str(),
        Some(
            "list"
                | "metrics"
                | "overview"
                | "accounts"
                | "notices"
                | "recovery_log"
                | "history"
                | "photo"
                | "detail"
                | "video"
                | "agents"
                | "timers"
                | "requests"
                | "goal_info"
                | "questions"
                | "models"
                | "receipt"
                | "upload_status"
                | "state"
        )
    )
}
fn remote_call(code: &str, req: &Value) -> Result<Value, &'static str> {
    #[cfg(target_os = "android")]
    if CONTEXT.get().is_none() {
        return Err("Chưa khởi tạo kết nối Android");
    }
    let previous = ACTIVE
        .lock()
        .map_err(|_| "Đang đổi mạng")?
        .replace(code.to_string());
    if let Some(old) = previous.filter(|k| k != code) {
        disconnect(&old);
    }
    let key = match remote_key(code) {
        Ok(key) => key,
        Err(_) => {
            return Err("Chưa xác nhận được kết nối từ xa. Kiểm tra biên nhận trước khi gửi lại.");
        }
    };
    match peerlink::request_observed(&key, req) {
        Ok((value, path)) => Ok(with_route(
            value,
            route_label(path.opened),
            route_label(path.received),
        )),
        Err(_) if read_only(req) => {
            // A desktop restart invalidates the old QUIC session while the
            // saved device identity remains valid.  Force PeerLink to discard
            // that route and give read-only refreshes a bounded recovery path.
            // Writes deliberately never enter this branch because replaying a
            // write after an ambiguous transport failure could duplicate it.
            let _ = peerlink::network_change(&key);
            for delay in [150_u64, 350, 800] {
                std::thread::sleep(std::time::Duration::from_millis(delay));
                match peerlink::request_observed(&key, req) {
                    Ok(value) => {
                        return Ok(with_route(
                            value.0,
                            route_label(value.1.opened),
                            route_label(value.1.received),
                        ));
                    }
                    Err(_) => {}
                }
            }
            Err("Chưa xác nhận được kết nối từ xa. Kiểm tra biên nhận trước khi gửi lại.")
        }
        Err(_) => Err("Chưa xác nhận được kết nối từ xa. Kiểm tra biên nhận trước khi gửi lại."),
    }
}

fn rpc(addr: &str, code: &str, body: &str) -> Result<Value, &'static str> {
    let key = Credential::parse(code)?;
    let req: Value = serde_json::from_str(body).map_err(|_| "Yêu cầu không hợp lệ")?;
    if req["action"] == "__disconnect_remote" {
        if let Ok(mut active) = ACTIVE.lock() {
            if active.as_deref() == Some(code) {
                *active = None;
            }
        }
        disconnect(code);
        return Ok(json!({}));
    }
    if addr == "auto" {
        return remote_call(code, &req);
    }
    let addr = addr.parse().map_err(|_| "Địa chỉ máy tính không hợp lệ")?;
    // Never retry a command after a transport error. Only reads may change routes.
    if ACTIVE.lock().is_ok_and(|k| k.as_deref() == Some(code)) {
        match remote_call(code, &req) {
            Err(_) if read_only(&req) => (),
            result => return result,
        }
        let response = client(addr, &key, &req)?;
        if let Ok(mut active) = ACTIVE.lock() {
            if active.as_deref() == Some(code) {
                *active = None;
            }
        }
        disconnect(code);
        return Ok(with_route(response, "socket", "socket"));
    }
    match client(addr, &key, &req) {
        Ok(value) => Ok(with_route(value, "socket", "socket")),
        Err(_) if read_only(&req) => remote_call(code, &req),
        Err(error) => Err(error),
    }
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
