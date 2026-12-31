#![cfg(target_os = "android")]
slint::include_modules!();
mod account_list;
mod addon_list;
mod ahead;
mod android_bubble;
mod android_files;
mod android_gallery;
mod android_media;
mod android_notifications;
mod android_qr;
mod android_update;
mod android_upgrade;
mod apk_client;
#[path = "avatar.rs"]
mod avatar;
mod cards;
mod chats;
mod chips;
mod composer;
mod context_window;
mod desktop_reading;
mod display;
mod glyphs;
mod history_find;
mod history_model;
mod inspector;
mod list_delta;
mod live;
mod menus;
mod mobile_metrics;
mod mobile_reading;
mod model_family;
mod picker;
mod pools;
mod questions;
mod read_state;
mod selection;
mod session_list;
mod sift;
mod slash;
mod statistics;
mod tool_details;
mod upload;
mod when;
use serde_json::{Value, json};

mod native_notify;
mod notice_route;
mod remote;
use remote::{peer_request, peer_request_bounded};
use slint::{Model, ModelRc, VecModel};
use std::sync::atomic::Ordering;
use std::{
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
};

/// Reads a word carried by the intent that opened this window. NativeActivity
/// does not expose intent extras through Slint; routing stays in Rust state.
fn intent_text(app: &slint::android::AndroidApp, key: &str) -> Option<String> {
    use jni::{
        JavaVM,
        objects::{JObject, JString, JValue},
    };
    eprintln!("claudex_native_ui: reading notification intent");
    unsafe {
        let vm = match JavaVM::from_raw(app.vm_as_ptr() as *mut _) {
            Ok(vm) => vm,
            Err(_) => {
                eprintln!("claudex_native_ui: notification intent vm unavailable");
                return None;
            }
        };
        let mut env = match vm.attach_current_thread() {
            Ok(env) => env,
            Err(_) => {
                eprintln!("claudex_native_ui: notification intent attach failed");
                return None;
            }
        };
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        let intent = match env
            .call_method(&activity, "getIntent", "()Landroid/content/Intent;", &[])
            .and_then(|v| v.l())
        {
            Ok(intent) => intent,
            Err(_) => {
                eprintln!("claudex_native_ui: notification intent getIntent failed");
                return None;
            }
        };
        let name = match env.new_string(key) {
            Ok(name) => name,
            Err(_) => {
                eprintln!("claudex_native_ui: notification intent key failed");
                return None;
            }
        };
        let value = match env
            .call_method(
                &intent,
                "getStringExtra",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&name.into())],
            )
            .and_then(|v| v.l())
        {
            Ok(value) => value,
            Err(_) => {
                eprintln!("claudex_native_ui: notification intent extra failed");
                return None;
            }
        };
        if value.is_null() {
            eprintln!("claudex_native_ui: intent has no {key}");
            None
        } else {
            let result = env.get_string(&JString::from(value)).ok().map(Into::into);
            eprintln!(
                "claudex_native_ui: notification intent target present={}",
                result.is_some()
            );
            result
        }
    }
}

/// The list as last put together, which the computer sends changes to.
fn held_list() -> std::sync::MutexGuard<'static, list_delta::Held> {
    static HELD: std::sync::LazyLock<Mutex<list_delta::Held>> =
        std::sync::LazyLock::new(Default::default);
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Read the likeliest chats before they are opened, one after another and
/// behind everything somebody waits for.
fn read_ahead(ui: &App, code: &str) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let owner = cache_owner(code);
    let rows: Vec<_> = ui.get_sessions().iter().collect();
    let Ok(wanted) = ahead::AHEAD
        .lock()
        .map(|mut a| a.wanted(&owner, &rows, ui.get_selected_id().as_str()))
    else {
        return;
    };
    if wanted.is_empty() || BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    eprintln!("claudex_native_ui: reading ahead chats={}", wanted.len());
    let code = code.to_owned();
    thread::spawn(move || {
        for (id, epoch) in wanted {
            let request = json!({"action":"history","thread":id,"session":true,"limit":32,
                "quick_tail":true,"_later":true});
            if remote::weak() {
                break;
            }
            // Lost, it is only not ahead; whatever is wrong shows elsewhere.
            let Ok(reply) = peer_request(&code, &request) else {
                break;
            };
            if let Ok(mut ahead) = ahead::AHEAD.lock() {
                ahead.keep(&owner, &id, epoch, reply);
            }
        }
        BUSY.store(false, Ordering::Release);
    });
}

fn activity_focused(app: &slint::android::AndroidApp) -> bool {
    use jni::{JavaVM, objects::JObject};
    unsafe {
        let Ok(vm) = JavaVM::from_raw(app.vm_as_ptr() as *mut _) else {
            return false;
        };
        let Ok(mut env) = vm.attach_current_thread() else {
            return false;
        };
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        env.call_method(&activity, "hasWindowFocus", "()Z", &[])
            .and_then(|v| v.z())
            .unwrap_or(false)
    }
}

fn android_preferences_path(app: &slint::android::AndroidApp) -> Option<std::path::PathBuf> {
    app.internal_data_path()
        .map(|path| path.join("cockdex-preferences.txt"))
}

fn load_android_preferences(app: &slint::android::AndroidApp) -> (bool, bool) {
    let raw = android_preferences_path(app)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    let mut lines = raw.lines().map(str::trim);
    (
        lines.next().map(|v| v != "0").unwrap_or(true),
        lines.next().map(|v| v != "0").unwrap_or(true),
    )
}

fn save_android_preferences(app: &slint::android::AndroidApp, notifications: bool, startup: bool) {
    let Some(path) = android_preferences_path(app) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(
        path,
        format!("{}\n{}\n", notifications as u8, startup as u8),
    );
}

fn android_stats_snapshot_path(app: &slint::android::AndroidApp) -> Option<std::path::PathBuf> {
    app.internal_data_path()
        .map(|path| path.join("cockdex-stats.json"))
}

fn android_sessions_cache_path(app: &slint::android::AndroidApp) -> Option<std::path::PathBuf> {
    app.internal_data_path()
        .map(|path| path.join("cockdex-sessions.json"))
}

fn cache_owner(pairing: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(pairing.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn write_android_sessions_cache(path: &std::path::Path, pairing: &str, reply: &Value) {
    let Some(chats) = reply.get("chats").filter(|value| value.is_array()) else {
        return;
    };
    let payload = json!({"owner": cache_owner(pairing), "chats": chats});
    let Ok(encoded) = serde_json::to_vec(&payload) else {
        return;
    };
    let temporary = path.with_extension("json.tmp");
    let write_result = std::fs::write(&temporary, encoded);
    if write_result.is_ok() {
        if std::fs::rename(&temporary, path).is_err() {
            let _ = std::fs::remove_file(temporary);
            eprintln!("claudex_native_ui: sessions cache commit failed");
            return;
        }
        eprintln!(
            "claudex_native_ui: sessions cache written chats={} path={}",
            chats.as_array().map_or(0, Vec::len),
            path.display()
        );
    } else {
        eprintln!(
            "claudex_native_ui: sessions cache write failed path={} error={:?}",
            path.display(),
            write_result.err()
        );
    }
}

fn write_android_stats_snapshot(
    path: &std::path::Path,
    pairing: &str,
    metrics: &Value,
    sessions: &[Session],
    status: &str,
) {
    let mut snapshot = metrics.clone();
    if let Value::Object(ref mut object) = snapshot {
        let owner = if pairing.is_empty() {
            String::new()
        } else {
            cache_owner(pairing)
        };
        object.insert("owner".into(), json!(owner));
        let active = sessions
            .iter()
            .filter(|session| session.active)
            .map(|session| session.title.to_string())
            .collect::<Vec<_>>();
        if !object.get("active").is_some_and(Value::is_array) {
            object.insert("active".into(), json!(active));
        }
        object.insert("status".into(), json!(status));
        object.insert(
            "updated_epoch".into(),
            json!(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            ),
        );
    }
    let Ok(encoded) = serde_json::to_vec(&snapshot) else {
        return;
    };
    let temporary = path.with_extension("json.tmp");
    if std::fs::write(&temporary, encoded).is_ok() {
        let _ = std::fs::rename(temporary, path);
    }
}

fn request_android_widget_update(app: &slint::android::AndroidApp) {
    use jni::{
        JavaVM,
        objects::{JObject, JValue},
    };
    unsafe {
        let Ok(vm) = JavaVM::from_raw(app.vm_as_ptr() as *mut _) else {
            return;
        };
        let Ok(mut env) = vm.attach_current_thread() else {
            return;
        };
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        let Ok(action) = env.new_string("com.riseon.cockdex.UPDATE_STATS") else {
            return;
        };
        let action: JObject = action.into();
        let Ok(intent) = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        ) else {
            return;
        };
        let Ok(package) = env
            .call_method(&activity, "getPackageName", "()Ljava/lang/String;", &[])
            .and_then(|value| value.l())
        else {
            return;
        };
        let _ = env.call_method(
            &intent,
            "setPackage",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&package)],
        );
        let _ = env.call_method(
            &activity,
            "sendBroadcast",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        );
    }
}

fn open_external_uri(app: &slint::android::AndroidApp, uri: &str) {
    if !uri.starts_with("http://") && !uri.starts_with("https://") {
        return;
    }
    use jni::{
        JavaVM,
        objects::{JObject, JValue},
    };
    unsafe {
        let Ok(vm) = JavaVM::from_raw(app.vm_as_ptr() as *mut _) else {
            return;
        };
        let Ok(mut env) = vm.attach_current_thread() else {
            return;
        };
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        let Ok(action) = env.new_string("android.intent.action.VIEW") else {
            return;
        };
        let Ok(uri_string) = env.new_string(uri) else {
            return;
        };
        let action: JObject = action.into();
        let uri_string: JObject = uri_string.into();
        let Ok(uri_obj) = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&uri_string)],
            )
            .and_then(|value| value.l())
        else {
            return;
        };
        let Ok(intent) = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        ) else {
            return;
        };
        let _ = env.call_method(
            &intent,
            "setData",
            "(Landroid/net/Uri;)Landroid/content/Intent;",
            &[JValue::Object(&uri_obj)],
        );
        let _ = env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        );
    }
}

fn sessions_from_reply(reply: &Value) -> Vec<Session> {
    let mut rows: Vec<Session> = reply["chats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some(Session {
                unread: read_state::reported_unread(
                    row["id"].as_str()?,
                    row["unread"] == true,
                    &row["read_revision"],
                ),
                id: row["id"].as_str()?.to_owned().into(),
                title: row["name"].as_str().unwrap_or("Phiên").to_owned().into(),
                task: row["task"].as_str().unwrap_or_default().into(),
                // Legacy list replies contain Desktop chats without a kind field.
                kind: row["kind"].as_str().unwrap_or("Desktop").to_owned().into(),
                updated: {
                    let at = row["updated_epoch"].as_u64().filter(|at| *at > 0);
                    // What a computer calls "now" is old by the time it is kept.
                    let said = row["updated"].as_str().map(str::to_owned);
                    said.filter(|_| at.is_none())
                        .unwrap_or_else(|| {
                            let mut t = at.or(row["updated"].as_u64()).unwrap_or_default();
                            if t == 0 {
                                return String::new();
                            }
                            if t > 10_000_000_000 {
                                t /= 1000;
                            }
                            let age = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs()
                                .saturating_sub(t);
                            match age {
                                0..=59 => "bây giờ".into(),
                                60..=3599 => format!("{} phút trước", age / 60),
                                3600..=86399 => format!("{} giờ trước", age / 3600),
                                _ => format!("{} ngày trước", age / 86400),
                            }
                        })
                        .into()
                },
                active: row["active"]
                    .as_bool()
                    .or_else(|| row["running"].as_bool())
                    .unwrap_or(false),
                since: row["since"].as_i64().unwrap_or(0) as i32,
                pending: row["pending"] == true,
                compacting: row["compacting"] == true,
                failure: row["failure"].as_str().unwrap_or_default().into(),
                retry: row["retry"].as_str().unwrap_or_default().into(),
                // A computer that does not say so knows only Codex sessions.
                behind: row["behind"] == true,
                reconnecting: row["reconnecting"] == true,
                control: row["control"]
                    .as_bool()
                    .unwrap_or(row["kind"].as_str().unwrap_or("Desktop") == "Desktop"),
                updated_epoch: row["updated_epoch"]
                    .as_f64()
                    .or_else(|| row["updated"].as_f64())
                    .map(|v| if v > 10_000_000_000.0 { v / 1000.0 } else { v })
                    .unwrap_or(0.0) as i32,
            })
        })
        .collect();
    session_list::sort(&mut rows);
    rows
}

use session_list::{apply_activity, merge_supplemental};

static LAST_METRICS: std::sync::LazyLock<Mutex<Option<mobile_metrics::Sample>>> =
    std::sync::LazyLock::new(Default::default);

fn latest_metrics(code: &str, fallback: &Value) -> Value {
    let owner = cache_owner(code);
    if let Some(value) = LAST_METRICS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|sample| sample.recent(&owner, std::time::Instant::now()))
    {
        return value.clone();
    }
    fallback.clone()
}

fn publish_sessions(
    ui: &App,
    mut rows: Vec<Session>,
    metrics: &Value,
    code: &str,
    target: &Mutex<notice_route::Pending>,
) {
    ui.set_catalog_loaded(true);
    let metrics = latest_metrics(code, metrics);
    apply_activity(&mut rows, &metrics, read_state::reported_unread);
    for row in &mut rows {
        row.unread = read_state::reconcile_unread(row.id.as_str(), row.unread);
    }
    publish_metrics(ui, &metrics, code);
    session_list::sort(&mut rows);
    let resolved = target
        .lock()
        .unwrap()
        .resolve(std::time::Instant::now(), |id| {
            rows.iter().any(|r| r.id.as_str() == id)
        });
    if !ui.get_sessions().iter().eq(rows.iter().cloned()) {
        ui.set_sessions(ModelRc::from(Rc::new(VecModel::from(rows))));
    }
    if let Some(id) = resolved {
        ui.invoke_reveal_notice(id.into());
    }
}

fn publish_metrics(ui: &App, metrics: &Value, code: &str) {
    if metrics.is_object() && metrics.get("error").is_none() {
        let host = code.to_owned();
        avatar::follow(ui, metrics["avatars"].as_str(), move |body| {
            peer_request(&host, body)
        });
        let name: String = metrics["computer"]
            .as_str()
            .unwrap_or("")
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        ui.set_peer_name(name.into());
        pools::show(ui.global(), &pools::told(metrics));
    }
}

// The list timer and the independent quota timer overlap every 15 seconds.
// A list can finish just after its matching metrics call. Reuse only a
// successful same-host sample from this burst; in-flight calls already join
// in peer_request_bounded. Never retain credentials or a failed response.
fn read_metrics(code: &str) -> Result<Value, String> {
    let owner = cache_owner(code);
    if let Some(value) = LAST_METRICS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|sample| sample.recent(&owner, std::time::Instant::now()))
    {
        return Ok(value.clone());
    }
    let started = std::time::Instant::now();
    let metrics = peer_request_bounded(
        code,
        &json!({"action":"metrics","watch_accounts":true,"compact":true}),
        std::time::Duration::from_secs(10),
    )?;
    mobile_metrics::Sample::record(
        &mut LAST_METRICS.lock().unwrap(),
        owner,
        started,
        std::time::Instant::now(),
        &metrics,
    );
    Ok(metrics)
}

// Only called from the UI event loop, which also serializes list admission.
// Busy reads may fail or expire. Leave the marker intact until a usable
// list has been delivered to the UI or the replacement read is admitted.
fn refresh_recovered_list(ui: &App, code: &str, busy: bool) {
    if !ui.get_pairing_open() && !ui.get_pairing_busy() && remote::take_list_refresh(code, busy) {
        eprintln!("claudex_peer: requesting list after route recovery");
        ui.invoke_connect_remote(code.into());
    }
}

fn refresh_remote_metrics(
    weak: slint::Weak<App>,
    key: Arc<Mutex<String>>,
    busy: Arc<std::sync::atomic::AtomicBool>,
    list_busy: Arc<std::sync::atomic::AtomicBool>,
) {
    let code = key.lock().unwrap().clone();
    if code.is_empty() || busy.swap(true, Ordering::AcqRel) {
        return;
    }
    thread::spawn(move || {
        let metrics = read_metrics(&code);
        // Field presence only: do not log account data, host keys or errors
        // which may contain transport internals.
        eprintln!(
            "claudex_native_ui: independent metrics received={} fields={}",
            metrics
                .as_ref()
                .is_ok_and(|v| v.is_object() && v.get("error").is_none()),
            metrics
                .as_ref()
                .map_or(0, |v| ["hours", "reported_hours", "week", "speed", "auth"]
                    .into_iter()
                    .filter(|field| v[*field].is_number())
                    .count())
        );
        let _ = slint::invoke_from_event_loop(move || {
            busy.store(false, Ordering::Release);
            if *key.lock().unwrap() != code {
                return;
            }
            if let Some(ui) = weak.upgrade()
                && let Ok(metrics) = metrics
            {
                let metrics = latest_metrics(&code, &metrics);
                let mut rows: Vec<_> = ui.get_sessions().iter().collect();
                apply_activity(&mut rows, &metrics, read_state::reported_unread);
                for row in &mut rows {
                    row.unread = read_state::reconcile_unread(row.id.as_str(), row.unread);
                }
                session_list::sort(&mut rows);
                if !ui.get_sessions().iter().eq(rows.iter().cloned()) {
                    ui.set_sessions(ModelRc::from(Rc::new(VecModel::from(rows))));
                }
                publish_metrics(&ui, &metrics, &code);
                // An independent successful response from this exact host is
                // current evidence even if the heavier list timed out.
                if metrics["active_ids"].is_array()
                    && ui.get_connection_status().starts_with("Mất kết nối")
                {
                    ui.set_connection_status("Đã kết nối".into());
                }
                // A fresh connection may be established by the 5s quota
                // timer. Do not wait for the next 15s directory tick. Use
                // the same serialized refresh as the ordinary list timer.
                if metrics.is_object() && metrics.get("error").is_none() {
                    refresh_recovered_list(&ui, &code, list_busy.load(Ordering::Acquire));
                }
            }
        });
    });
}

fn messages_from_reply(reply: &Value) -> Vec<Message> {
    display::grouped(
        reply["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let wire = display::wire(row)?;
                Some(display::message_with_media(
                    wire,
                    display::media_tiles(row, reply["thread"].as_str().unwrap_or_default()),
                ))
            }),
    )
}

fn apply_history_activity(ui: &App, reply: &Value) {
    let (Some(id), Some(compacting)) = (reply["thread"].as_str(), reply["compacting"].as_bool())
    else {
        return;
    };
    let model = ui.get_sessions();
    let found = model.iter().enumerate().find(|(_, r)| r.id.as_str() == id);
    let Some((index, old)) = found else { return };
    let mut row = old.clone();
    row.compacting = compacting;
    // A computer that does not say leaves it to the list.
    if let Some(active) = reply["active"].as_bool() {
        row.active = active;
        row.since = if active {
            reply["since"].as_i64().unwrap_or(0) as i32
        } else {
            0
        };
    }
    row.active |= compacting;
    if row.active {
        row.failure = "".into();
    }
    if row != old {
        model.set_row_data(index, row);
    }
}

// Retain matching delegates (including expanded action groups) when replacing
// the quick suffix with authoritative rows. Never force a reader back to end.
fn reconcile_history_preview(ui: &App, rows: Vec<Message>) {
    let model = ui.get_messages();
    let old: Vec<_> = model.iter().collect();
    let same = |a: &Message, b: &Message| {
        a.author == b.author
            && a.communication == b.communication
            && a.peer_label == b.peer_label
            && a.sender == b.sender
            && a.recipient == b.recipient
            && a.direction == b.direction
            && a.wire_body == b.wire_body
            && a.body == b.body
            && a.time == b.time
            && a.media_kind == b.media_kind
            && a.media_label == b.media_label
            && a.actions.row_count() == b.actions.row_count()
            && a.actions.iter().zip(b.actions.iter()).all(|(x, y)| {
                x.id == y.id
                    && x.kind == y.kind
                    && x.status == y.status
                    && x.title == y.title
                    && x.detail == y.detail
                    && x.elapsed == y.elapsed
                    && x.duration == y.duration
                    && x.images == y.images
                    && x.image_pos == y.image_pos
                    && x.brief == y.brief
                    && x.source == y.source
            })
    };
    let mut best = (0, 0, 0);
    for (i, a) in old.iter().enumerate() {
        for (j, b) in rows.iter().enumerate() {
            if !same(a, b) {
                continue;
            }
            let count = old[i..]
                .iter()
                .zip(&rows[j..])
                .take_while(|(a, b)| same(a, b))
                .count();
            if count > best.2 {
                best = (i, j, count);
            }
        }
    }
    let (old_start, new_start, count) = best;
    eprintln!(
        "claudex_native_ui: history commit overlap={count} follow_end={}",
        ui.get_follow_end()
    );
    let anchor = ui.get_anchor_index().max(0) as usize;
    let anchored = !ui.get_follow_end() && (old_start..old_start + count).contains(&anchor);
    let distance = (ui.get_chat_height() + ui.get_chat_position() - ui.get_chat_visible()).max(0.);
    if anchored {
        ui.set_anchor_index((new_start + anchor - old_start) as i32);
        ui.set_anchor_height(ui.get_chat_height().max(1.));
    } else if !ui.get_follow_end() {
        ui.set_anchor_height(0.);
    }
    if count == 0 {
        ui.set_messages(history_model::new(rows));
    } else {
        for i in (old_start + count..old.len()).rev() {
            let _ = model.remove_row(i);
        }
        for _ in 0..old_start {
            let _ = model.remove_row(0);
        }
        if new_start > 0 {
            let updated = history_model::prepend(&model, rows[..new_start].to_vec());
            debug_assert!(updated == model);
        }
        for (i, row) in rows[new_start..new_start + count].iter().enumerate() {
            // Keep delegate identity, but always adopt canonical routing,
            // status, media positions and metadata.
            model.set_row_data(new_start + i, row.clone());
        }
        for row in &rows[new_start + count..] {
            let _ = model.push_row(row.clone());
        }
    }
    if !ui.get_desktop_reading_enabled() && !anchored && !ui.get_follow_end() {
        let weak = ui.as_weak();
        let retained = ui.get_messages();
        slint::Timer::single_shot(std::time::Duration::from_millis(1), move || {
            if let Some(ui) = weak.upgrade()
                && !ui.get_follow_end()
                && ui.get_messages() == retained
            {
                ui.set_chat_position(
                    (ui.get_chat_visible() + distance - ui.get_chat_height()).min(0.),
                );
            }
        });
    }
}

fn load_page(
    ui: &App,
    code: String,
    id: String,
    before: Option<u64>,
    paging: Arc<Mutex<(u64, Option<u64>, bool, Option<u64>)>>,
    reading: desktop_reading::Reading,
) {
    let generation = {
        let mut state = paging.lock().unwrap();
        if before.is_none() {
            state.0 += 1;
            state.1 = None;
            state.3 = None;
        } else if state.2 || state.1 != before {
            return;
        }
        state.2 = true;
        state.0
    };
    let weak = ui.as_weak();
    thread::spawn(move || {
        let limit = if remote::weak() { 12 } else { 32 };
        let mut req = json!({"action":"history","thread":id,"session":true,"limit":limit});
        if let Some(cursor) = before {
            req["before"] = json!(cursor);
        } else {
            req["quick_tail"] = json!(true);
        }
        let ahead = before
            .is_none()
            .then(|| ahead::AHEAD.lock().ok()?.take(&cache_owner(&code), &id))
            .flatten();
        let early = ahead.is_some();
        let mut result = ahead.map_or_else(
            || peer_request_bounded(&code, &req, std::time::Duration::from_secs(25)),
            Ok,
        );
        let preview = before.is_none()
            && result.as_ref().is_ok_and(|v| {
                v["preview"] == true && v["thread"] == id && v["messages"].is_array()
            });
        if preview {
            let reply = result.as_ref().unwrap().clone();
            let preview_rows = reply["messages"].as_array().map_or(0, Vec::len);
            let preview_ui = weak.clone();
            let preview_id = id.clone();
            let preview_page = paging.clone();
            let preview_reading = reading.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = preview_ui.upgrade() else {
                    return;
                };
                if ui.get_selected_id().as_str() != preview_id
                    || preview_page.lock().unwrap().0 != generation
                {
                    return;
                }
                // Preview offsets and read revisions are not authoritative.
                // Keep send, ACK, older paging and tail polling disabled.
                let rows = messages_from_reply(&reply);
                eprintln!("claudex_native_ui: history preview visible={}", rows.len());
                // A preview is only the tail, so it lies at the bottom from the start.
                ui.set_history_more(true);
                ui.set_messages(history_model::new(rows));
                preview_reading.model_changed(&ui);
                ui.set_connection_status("Đang đọc đầy đủ lịch sử…".into());
            });
            req.as_object_mut().unwrap().remove("quick_tail");
            req["limit"] = json!(ahead::indexed_tail_limit(preview_rows, remote::weak()));
            // The same worker immediately starts the canonical read; no UI
            // callback, timer or acknowledgement is needed to make progress.
            result = peer_request_bounded(&code, &req, std::time::Duration::from_secs(25));
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_selected_id().as_str() != id || paging.lock().unwrap().0 != generation {
                return;
            }
            let reply = match result {
                Ok(v) if v["thread"] == id && v["messages"].is_array() && v["preview"] != true => v,
                other => {
                    paging.lock().unwrap().2 = false;
                    ui.set_history_more(false);
                    if before.is_none() {
                        // Keep the existing visible retry affordance available;
                        // a preview must never disguise a failed canonical read.
                        ui.set_messages(history_model::new(Vec::new()));
                        ui.set_history_error(true);
                    } else {
                        ui.set_older_error(true);
                    }
                    ui.set_connection_status(match other {
                        Ok(v) => v["error"]
                            .as_str()
                            .unwrap_or("Không đọc được lịch sử")
                            .into(),
                        Err(e) => e.into(),
                    });
                    return;
                }
            };
            if before.is_some() && mobile_reading::generation_changed(&reply) {
                paging.lock().unwrap().2 = false;
                ui.set_history_ready(false);
                read_state::forget(&id);
                reading.select(&ui, &id, true);
                ui.invoke_select_session(id.into());
                return;
            }
            apply_history_activity(&ui, &reply);
            let cursor = reply["messages"]
                .as_array()
                .and_then(|r| r.iter().filter_map(|m| m["pos"].as_u64()).min())
                .filter(|v| reply["more"] == true && before.is_none_or(|b| *v < b));
            let rows = messages_from_reply(&reply);
            let oldest = reply["messages"]
                .as_array()
                .and_then(|r| r.iter().filter_map(|m| m["pos"].as_u64()).min())
                .unwrap_or(0);
            if before.is_none() && preview {
                reading.before_replace(&ui);
            }
            reading.loaded(oldest);
            eprintln!(
                "claudex_native_ui: history received={} visible={}",
                reply["messages"].as_array().map_or(0, Vec::len),
                rows.len()
            );
            if before.is_some() {
                eprintln!(
                    "claudex_native_ui: before_prepend height={} y={}",
                    ui.get_chat_height(),
                    ui.get_chat_position()
                );
                let mut rows = rows;
                display::seam(&ui, &mut rows);
                reading.before_prepend(&ui, rows.len());
                history_model::insert_older(&ui, rows);
            } else if preview {
                reconcile_history_preview(&ui, rows);
            } else {
                ui.set_anchor_height(0.);
                ui.set_messages(history_model::new(rows));
            }
            reading.model_changed(&ui);
            ui.invoke_hydrate_media();
            ui.set_older_error(false);
            ui.set_history_error(false);
            ui.set_history_more(cursor.is_some());
            if before.is_none() {
                composer::stand_again(&ui);
            }
            ui.set_history_ready(true);
            reading.restore_ready(&ui);
            if before.is_none() {
                mobile_reading::remember_generation(&reply);
                read_state::loaded(&id, reply["session"]["read_revision"].clone());
            }
            let mut state = paging.lock().unwrap();
            if before.is_none() {
                state.3 = reply["messages"]
                    .as_array()
                    .and_then(|rows| rows.iter().filter_map(|r| r["pos"].as_u64()).max());
            }
            state.1 = cursor;
            state.2 = false;
            drop(state);
            ui.set_connection_status("Đã kết nối".into());
            mobile_reading::prefetch(&ui);
            if early {
                live::CHAT_DUE.store(true, Ordering::Release);
            }
            live::chat_read();
        });
    });
}

#[unsafe(no_mangle)]
pub fn android_on_create(_state: &android_activity::OnCreateState) {
    // Defining the lifecycle hook makes android-activity install its bounded
    // stdio-to-logcat bridge before the native main loop starts. This keeps
    // native startup failures diagnosable on devices and emulators.
    eprintln!("claudex_native_ui: android_on_create");
}

thread_local! {
    static WINDOW: std::cell::RefCell<Option<slint::Weak<App>>> =
        const { std::cell::RefCell::new(None) };
}

/// Finding the computer takes about as long as drawing the first screen, so
/// both start together. A bubble has no connection of its own.
fn reach_early(app: &slint::android::AndroidApp) {
    if std::fs::read_to_string("/proc/self/cmdline").is_ok_and(|name| name.contains(':')) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        if let Ok(Some(code)) = android_upgrade::saved_peer(&app) {
            let _ = read_metrics(&code);
        }
    });
}

#[unsafe(no_mangle)]
pub fn android_main(app: slint::android::AndroidApp) {
    eprintln!("claudex_native_ui: android_main entered");
    // android-activity initializes ndk_context before entering android_main.
    // Iroh reuses that process context, so no second JNI initialization is
    // allowed here.
    reach_early(&app);
    slint::android::init_with_event_listener(app.clone(), |event| {
        use slint::android::android_activity::{MainEvent, PollEvent};
        if matches!(
            event,
            PollEvent::Main(MainEvent::Resume { .. } | MainEvent::GainedFocus)
        ) {
            // The window's own handling of the event comes first.
            slint::Timer::single_shot(std::time::Duration::ZERO, || {
                if let Some(ui) = WINDOW.with_borrow(|ui| ui.as_ref().and_then(|ui| ui.upgrade())) {
                    live::back(&ui);
                }
            });
        }
    })
    .expect("Slint Android backend");
    eprintln!("claudex_native_ui: Slint backend initialized");
    let ui = App::new().expect("native UI");
    glyphs::install();
    let reading = desktop_reading::Reading::bind(&ui);
    WINDOW.set(Some(ui.as_weak()));
    eprintln!("claudex_native_ui: App created");
    let media_client = Arc::new(android_media::Client::new(app.clone()));
    // A bubble opens on one conversation and stays there, but for that of
    // Claudex itself, which opens the list.
    let bubble = intent_text(&app, "bubbleSession")
        .and_then(|id| uuid::Uuid::parse_str(&id).ok())
        .map(|id| id.to_string());
    let one_chat = bubble.is_some();
    let in_bubble = one_chat || intent_text(&app, "bubbleList").is_some();
    ui.set_bubble(one_chat);
    ui.set_bubble_list(in_bubble && !one_chat);
    if in_bubble {
        android_bubble::connect(&ui, &app);
    }
    let list_app = app.clone();
    let list_ui = ui.as_weak();
    ui.on_open_list(move || {
        if !android_bubble::open(&list_app, None)
            && let Some(ui) = list_ui.upgrade()
        {
            ui.set_sidebar_collapsed(false);
        }
    });
    let leave = app.clone();
    ui.on_open_in_app(move |id| {
        let _ = android_upgrade::application_call(&leave, "openInApp", Some(id.as_str()));
    });
    // A phone viewport cannot fit the desktop sidebar and chat side by side.
    // Use compact navigation after a pairing key is already present. On the
    // first launch the pairing controls must remain visible so the user can
    // establish the first connection instead of seeing an empty collapsed rail.
    ui.set_mobile_layout(true);
    ui.set_session_readonly(true);
    account_list::bind(
        &ui,
        app.internal_data_path()
            .expect("Android private storage")
            .join("account-view.json"),
    );
    // Keep the Android monitor defaults aligned with the desktop native
    // surface. Alpha is a surface opacity percentage, while blur is expressed
    // as a radius value for a future platform compositor hook.
    ui.set_monitor_alpha(20.0);
    ui.set_monitor_blur(100.0);
    let (notifications_enabled, start_with_windows) = load_android_preferences(&app);
    let explicit = android_preferences_path(&app).is_some_and(|path| path.is_file());
    let flags = android_notifications::feed_settings(
        &app,
        if explicit {
            notifications_enabled as i32
        } else {
            -1
        },
        -1,
    )
    .unwrap_or(3);
    let notifications_enabled = flags & 1 != 0;
    ui.set_notifications_enabled(notifications_enabled);
    ui.set_notice_sources(android_notifications::notice_sources(&app, -1).unwrap_or(1));
    let source_app = app.clone();
    let source_ui = ui.as_weak();
    ui.on_toggle_notice_source(move |bit| {
        if !matches!(bit, 1 | 2 | 4 | 8 | 16 | 32) {
            return;
        }
        if let Some(a) = source_ui.upgrade()
            && let Some(current) = android_notifications::notice_sources(&source_app, -1)
            && let Some(saved) = android_notifications::notice_sources(&source_app, current ^ bit)
        {
            a.set_notice_sources(saved);
        }
    });
    ui.set_feed_enabled(flags & 2 != 0);
    ui.set_feed_running(flags & 4 != 0);
    ui.set_feed_push(flags & 8 != 0);
    let feed_app = app.clone();
    let feed_ui = ui.as_weak();
    ui.on_toggle_feed(move || {
        if let Some(a) = feed_ui.upgrade()
            && let Some(flags) =
                android_notifications::feed_settings(&feed_app, -1, (!a.get_feed_enabled()) as i32)
        {
            a.set_feed_enabled(flags & 2 != 0);
            a.set_feed_running(flags & 4 != 0);
            a.set_feed_push(flags & 8 != 0);
        }
    });
    ui.set_bubble_preference(android_notifications::bubble_preference(&app));
    let resolved_app = app.clone();
    ui.on_questions_resolved(move |id| {
        // The app's process takes the notice down once the bubble is closed.
        if in_bubble {
            return;
        }
        android_notifications::clear_question(&resolved_app, id.as_str());
    });
    let bubble_app = app.clone();
    ui.on_open_bubble_settings(move || {
        android_notifications::open_bubble_settings(&bubble_app);
    });
    let _update_timer = (!in_bubble).then(|| android_update::bind(&ui, &app));
    let feed_timer = slint::Timer::default();
    let feed_app = app.clone();
    let feed_ui = ui.as_weak();
    let mut away = false;
    feed_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(3),
        move || {
            let left = !activity_focused(&feed_app);
            let back = std::mem::replace(&mut away, left) && !left;
            if left {
                // A chat's bubble holds that chat when it is opened again.
                if one_chat && let Some(ui) = feed_ui.upgrade() {
                    ui.set_sidebar_collapsed(true);
                }
                return;
            }
            // The list slows down while nobody looks; catch up on return.
            if back && let Some(ui) = feed_ui.upgrade() {
                if !live::just_back() {
                    ui.invoke_catch_up();
                }
                if !in_bubble {
                    ui.invoke_reread_draft();
                }
            }
            if !in_bubble
                && let Some(a) = feed_ui.upgrade()
                && a.get_paired()
                && let Some(flags) = android_notifications::feed_settings(&feed_app, -1, -1)
            {
                a.set_feed_enabled(flags & 2 != 0);
                a.set_feed_running(flags & 4 != 0);
                a.set_feed_push(flags & 8 != 0);
                if a.get_current_view() == "settings" {
                    a.set_bubble_preference(android_notifications::bubble_preference(&feed_app));
                    if let Some(sources) = android_notifications::notice_sources(&feed_app, -1) {
                        a.set_notice_sources(sources);
                    }
                }
            }
        },
    );
    ui.set_start_with_windows(start_with_windows);
    let selected_id = Arc::new(Mutex::new(String::new()));
    // Consume the Java one-shot first; the intent extra is only a cold-start
    // fallback. This prevents warm clicks from being handled twice.
    let raw_notification_target =
        intent_text(&app, "noticeThread").filter(|value| !value.trim().is_empty());
    let notification_state = Arc::new(Mutex::new(
        android_notifications::AndroidNotifications::new(
            app.clone(),
            notifications_enabled && !in_bubble,
        ),
    ));
    let notification_target = bubble.or_else(|| {
        notification_state
            .lock()
            .unwrap()
            .consume_click(raw_notification_target)
    });
    let pairing_app = app.clone();
    let saved_pairing = match android_upgrade::saved_peer(&app) {
        Ok(code) => code.unwrap_or_default(),
        Err(error) => {
            ui.set_pairing_notice(error.into());
            String::new()
        }
    };
    if !saved_pairing.is_empty() {
        notification_state
            .lock()
            .unwrap()
            .reset_host(cache_owner(&saved_pairing));
    }
    composer::bind_previews(&ui, &app);
    let _draft_writer = composer::bind_scoped(
        &ui,
        app.internal_data_path()
            .expect("Android internal files")
            .join("drafts"),
        if saved_pairing.is_empty() {
            String::new()
        } else {
            cache_owner(&saved_pairing)
        },
    );
    // Keep the navigation visible on mobile after a restart. Collapsing the
    // rail solely because a pairing key exists hid the session list while the
    // reconnect was still in flight and made Android look unlike desktop.
    ui.set_sidebar_collapsed(one_chat);
    let pairing_key = Arc::new(Mutex::new(saved_pairing.clone()));
    let avatar_app = app.clone();
    avatar::bind(
        &ui,
        app.internal_data_path().expect("private files"),
        move |id| {
            let _ = android_upgrade::application_call(&avatar_app, "refreshNativeAvatar", Some(id));
        },
    );
    apk_client::bind(&ui, app.clone(), pairing_key.clone());
    android_gallery::bind(&ui, app.clone());

    let stats_snapshot_path = android_stats_snapshot_path(&app);
    let sessions_cache_path = android_sessions_cache_path(&app);
    eprintln!(
        "claudex_native_ui: sessions cache path={:?}",
        sessions_cache_path
    );
    if saved_pairing.is_empty()
        && !in_bubble
        && let Some(path) = stats_snapshot_path.as_deref()
    {
        write_android_stats_snapshot(
            path,
            "",
            &json!({"error":"Chưa ghép nối"}),
            &[],
            "Chưa ghép nối",
        );
    }
    let session_model = Rc::new(VecModel::from(Vec::<Session>::new()));
    ui.set_sessions(ModelRc::from(session_model.clone()));
    let mut cache_loaded = false;
    if !saved_pairing.is_empty()
        && let Some(path) = sessions_cache_path.as_deref()
        && let Ok(raw) = std::fs::read_to_string(path)
        && let Ok(cache) = serde_json::from_str::<Value>(&raw)
        && cache["owner"] == cache_owner(&saved_pairing)
        && cache["chats"].is_array()
    {
        let cached_reply = json!({"chats": cache["chats"].clone()});
        let mut cached_rows = sessions_from_reply(&cached_reply);
        if let Some(rows) = cache["chats"].as_array() {
            *held_list() = list_delta::Held::kept(&saved_pairing, rows.clone());
        }
        session_list::sort(&mut cached_rows);
        ui.set_sessions(ModelRc::from(Rc::new(VecModel::from(cached_rows))));
        cache_loaded = true;
        eprintln!("claudex_native_ui: sessions cache loaded");
    }
    ui.set_messages(ModelRc::default());
    let card_key = pairing_key.clone();
    let search_key = pairing_key.clone();
    history_find::bind(&ui, move |request| {
        let key = search_key.lock().unwrap().clone();
        let reply = peer_request_bounded(&key, request, std::time::Duration::from_secs(25))?;
        if *search_key.lock().unwrap() != key {
            return Err("Máy tính đã đổi".into());
        }
        Ok(reply)
    });
    cards::bind(&ui, move |id, cursor| {
        let key = card_key.lock().unwrap().clone();
        let page = cards::remote(&key, id, cursor)?;
        if *card_key.lock().unwrap() != key {
            return Err("Máy tính đã đổi".into());
        }
        Ok(page)
    });
    session_list::bind_views(
        &ui,
        app.internal_data_path()
            .expect("private files")
            .join("session-views.json"),
    );
    let _clock = session_list::bind(&ui);
    menus::bind(&ui);
    let read_app = app.clone();
    let read_key = pairing_key.clone();
    let read_ack_ui = ui.as_weak();
    let _read_clock = read_state::bind(
        &ui,
        move || activity_focused(&read_app),
        move |id, evidence| {
            let code = read_key.lock().unwrap().clone();
            let weak = read_ack_ui.clone();
            thread::spawn(move || {
                let result = peer_request_bounded(
                    &code,
                    &json!({"action":"mark_read","thread":id,"read_revision":evidence}),
                    std::time::Duration::from_secs(8),
                );
                if result
                    .as_ref()
                    .is_ok_and(|reply| reply["ok"] == true && reply["thread"] == id)
                {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            read_state::acknowledged(&ui, &id, evidence);
                        }
                    });
                }
            });
        },
    );
    ui.set_paired(!saved_pairing.is_empty());
    ui.set_connection_status(
        if saved_pairing.is_empty() {
            "Nhập mã ghép nối để bắt đầu"
        } else if cache_loaded {
            "Đang khôi phục kết nối · dữ liệu đã lưu"
        } else {
            "Đang khôi phục kết nối…"
        }
        .into(),
    );
    let pending_target = Arc::new(Mutex::new(notice_route::Pending::default()));
    let known = |id: &str| ui.get_sessions().iter().any(|row| row.id.as_str() == id);
    let cached_target = notification_target
        .clone()
        .filter(|id| in_bubble && known(id));
    if let Some(target) = notification_target
        .clone()
        .filter(|_| cached_target.is_none())
    {
        pending_target
            .lock()
            .unwrap()
            .replace(target, std::time::Instant::now());
        ui.set_connection_status("Đang mở phiên từ thông báo…".into());
    }
    let weak = ui.as_weak();
    let stats_key = pairing_key.clone();
    statistics::bind(
        &ui,
        app.internal_data_path()
            .expect("private files")
            .join("statistics-view.json"),
        move |body| {
            let key = stats_key.lock().unwrap().clone();
            let result = peer_request(&key, body)?;
            if *stats_key.lock().unwrap() != key {
                return Err("Máy tính đã thay đổi".into());
            }
            Ok(result)
        },
    );
    let inspector_key = pairing_key.clone();
    inspector::bind(&ui, move |body| {
        let key = inspector_key.lock().unwrap().clone();
        let result = peer_request_bounded(&key, body, std::time::Duration::from_secs(24))?;
        if *inspector_key.lock().unwrap() != key {
            return Err("Máy tính đã thay đổi".into());
        }
        Ok(result)
    });
    let claude_key = pairing_key.clone();
    let _claude_accounts = account_list::bind_claude(&ui, move |body| {
        let key = claude_key.lock().unwrap().clone();
        let result = peer_request(&key, body)?;
        if *claude_key.lock().unwrap() != key {
            return Err("Máy tính đã thay đổi".into());
        }
        Ok(result)
    });
    let addon_key = pairing_key.clone();
    let _addons = addon_list::bind(&ui, move |body| {
        let key = addon_key.lock().unwrap().clone();
        let result = peer_request(&key, body)?;
        if *addon_key.lock().unwrap() != key {
            return Err("Máy tính đã thay đổi".into());
        }
        Ok(result)
    });
    let log_key = pairing_key.clone();
    account_list::bind_requests(&ui, move |body| {
        let key = log_key.lock().unwrap().clone();
        let result = peer_request(&key, body)?;
        if *log_key.lock().unwrap() != key {
            return Err("Máy tính đã thay đổi".into());
        }
        Ok(result)
    });
    let account_key = pairing_key.clone();
    let fetching = Arc::new(std::sync::atomic::AtomicBool::new(false));
    ui.on_refresh_accounts(move || {
        let code = account_key.lock().unwrap().clone();
        if code.is_empty() || fetching.swap(true, Ordering::AcqRel) {
            return;
        }
        let current = account_key.clone();
        let busy = fetching.clone();
        let account_ui = weak.clone();
        thread::spawn(move || {
            let reply = peer_request(&code, &json!({"action":"accounts"}));
            let _ = slint::invoke_from_event_loop(move || {
                busy.store(false, Ordering::Release);
                if *current.lock().unwrap() != code {
                    return;
                }
                if let Some(ui) = account_ui.upgrade() {
                    match reply {
                        Ok(value) => account_list::publish(&ui, &value),
                        Err(_) => account_list::notice(&ui, "Không cập nhật được tài khoản"),
                    }
                }
            });
        });
    });
    let weak = ui.as_weak();
    let metrics_key = pairing_key.clone();
    let metrics_busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let view_metrics_busy = metrics_busy.clone();
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let view_list_busy = busy.clone();
    let timer_list_busy = busy.clone();
    let nav_target = pending_target.clone();
    ui.on_switch_view(move |view| {
        if let Some(ui) = weak.upgrade() {
            nav_target.lock().unwrap().cancel();
            let view: slint::SharedString = session_list::view(view.as_str()).into();
            if view == "stats" {
                refresh_remote_metrics(
                    weak.clone(),
                    metrics_key.clone(),
                    view_metrics_busy.clone(),
                    view_list_busy.clone(),
                );
                ui.invoke_refresh_usage(false);
            }
            if view == "accounts" {
                ui.invoke_refresh_accounts();
                ui.invoke_refresh_claude();
            }
            if view == "settings" {
                ui.invoke_read_addons();
            }
            ui.set_sidebar_collapsed(view != "sessions");
            ui.set_current_view(view);
        }
    });
    // Quota must not wait for the (potentially large) session list or overview.
    // This read-only lane also updates an already-open statistics page after
    // the initial refresh timed out; at most one metrics-only read is active.
    let metrics_timer = slint::Timer::default();
    let metrics_ui = ui.as_weak();
    let metrics_key = pairing_key.clone();
    let metrics_app = app.clone();
    let mut tick = 0u8;
    metrics_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(5),
        move || {
            // Away from the app the list refresh brings the figures along. When
            // a chat already has its own 5s tail, one read in three is enough.
            if !activity_focused(&metrics_app) {
                return;
            }
            tick = (tick + 1) % 3;
            if tick != 0
                && (remote::weak()
                    || metrics_ui.upgrade().is_none_or(|ui| {
                        ui.get_current_view() == "sessions"
                            && ui.get_sidebar_collapsed()
                            && ui.get_history_ready()
                    }))
            {
                return;
            }
            refresh_remote_metrics(
                metrics_ui.clone(),
                metrics_key.clone(),
                metrics_busy.clone(),
                timer_list_busy.clone(),
            )
        },
    );
    let switching_host = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sending = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let picker_transition = switching_host.clone();
    let picker_key = pairing_key.clone();
    let question_key = pairing_key.clone();
    let question_transition = switching_host.clone();
    questions::bind_with_route(&ui, move || {
        let key = question_key.lock().unwrap().clone();
        let current = question_key.clone();
        let transition = question_transition.clone();
        Arc::new(move |body| {
            if transition.load(Ordering::Acquire) {
                return Err("Đang xác minh máy tính".into());
            }
            if *current.lock().unwrap() != key {
                return Err("Máy tính đã thay đổi".into());
            }
            let result = peer_request(&key, &body)?;
            if *current.lock().unwrap() != key {
                return Err("Máy tính đã thay đổi".into());
            }
            Ok(result)
        })
    });
    let (chat_transition, chat_key) = (picker_transition.clone(), picker_key.clone());
    chats::bind(&ui, move |body| {
        if chat_transition.load(Ordering::Acquire) {
            return Err("Đang xác minh máy tính mới".into());
        }
        let code = chat_key.lock().unwrap().clone();
        let reply = peer_request(&code, body)?;
        if *chat_key.lock().unwrap() != code {
            return Err("Máy tính đã thay đổi".into());
        }
        Ok(reply)
    });
    picker::bind(&ui, move |body| {
        if picker_transition.load(Ordering::Acquire) {
            return Err("Đang xác minh máy tính mới".into());
        }
        let code = picker_key.lock().unwrap().clone();
        let reply = peer_request(&code, body)?;
        if *picker_key.lock().unwrap() != code {
            return Err("Máy tính đã thay đổi".into());
        }
        Ok(reply)
    });
    let context_key = pairing_key.clone();
    let context_switching = switching_host.clone();
    let _context_timer = context_window::bind(&ui, move |body| {
        if context_switching.load(Ordering::Acquire) {
            return Err("Đang xác minh máy tính".into());
        }
        let code = context_key.lock().unwrap().clone();
        let reply = peer_request_bounded(&code, body, std::time::Duration::from_secs(10))?;
        if *context_key.lock().unwrap() != code {
            return Err("Máy tính đã thay đổi".into());
        }
        Ok(reply)
    });
    let weak = ui.as_weak();
    ui.on_toggle_monitor(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_monitor_visible(!ui.get_monitor_visible());
        }
    });
    let weak = ui.as_weak();
    ui.on_toggle_sidebar(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_sidebar_collapsed(!ui.get_sidebar_collapsed());
        }
    });
    let weak = ui.as_weak();
    ui.on_toggle_monitor_input(move || {
        if let Some(ui) = weak.upgrade() {
            let value = !ui.get_monitor_input();
            ui.set_monitor_input(value);
        }
    });
    let weak = ui.as_weak();
    let app_for_notifications = app.clone();
    let notifications_for_toggle = notification_state.clone();
    ui.on_toggle_notifications(move || {
        if let Some(ui) = weak.upgrade() {
            let value = !ui.get_notifications_enabled();
            ui.set_notifications_enabled(value);
            android_notifications::feed_settings(&app_for_notifications, value as i32, -1);
            save_android_preferences(&app_for_notifications, value, ui.get_start_with_windows());
            if let Ok(mut notifications) = notifications_for_toggle.lock() {
                notifications.set_enabled(value);
                if value {
                    notifications.request_permission();
                }
            }
        }
    });
    let weak = ui.as_weak();
    let app_for_startup = app.clone();
    ui.on_toggle_startup(move || {
        if let Some(ui) = weak.upgrade() {
            let value = !ui.get_start_with_windows();
            ui.set_start_with_windows(value);
            save_android_preferences(&app_for_startup, ui.get_notifications_enabled(), value);
        }
    });
    let weak = ui.as_weak();
    let pairing_key_for_connect = pairing_key.clone();
    let notification_target_for_deeplink = notification_target.clone();
    let qr_app = app.clone();
    let qr_ui = ui.as_weak();
    ui.on_scan_pairing(move || {
        if let Err(error) = android_qr::open(&qr_app)
            && let Some(ui) = qr_ui.upgrade()
        {
            ui.set_pairing_notice(error.into());
        }
    });
    let qr_poll = app.clone();
    let clicks = slint::Timer::default();
    let click_ui = ui.as_weak();
    let click_state = notification_state.clone();
    let click_target = pending_target.clone();
    let click_key = pairing_key.clone();
    let mut prompt = notifications_enabled;
    clicks.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(450),
        move || {
            let Some(ui) = click_ui.upgrade() else { return };
            if click_target
                .lock()
                .unwrap()
                .expire(std::time::Instant::now())
            {
                ui.set_connection_status("Không tìm thấy phiên của thông báo".into());
            }
            // What was scanned or pressed is for the app itself.
            if in_bubble {
                return;
            }
            if let Some(code) = android_qr::consume(&qr_poll) {
                ui.set_pairing_code(code.clone().into());
                ui.invoke_connect_remote(code.into());
            }
            let Some(mut state) = click_state.lock().ok() else {
                return;
            };
            if prompt && ui.get_paired() && ui.get_notifications_enabled() {
                prompt = false;
                state.request_permission();
            }
            let Some(id) = state.consume_click(None) else {
                return;
            };
            drop(state);
            if ui.get_sessions().iter().any(|row| row.id.as_str() == id) {
                ui.invoke_reveal_notice(id.into());
            } else {
                ui.invoke_reveal_notice("".into());
                click_target
                    .lock()
                    .unwrap()
                    .replace(id, std::time::Instant::now());
                ui.set_connection_status("Đang mở phiên từ thông báo…".into());
                let key = click_key.lock().unwrap().clone();
                if !key.is_empty() {
                    ui.invoke_connect_remote(key.into());
                }
            }
        },
    );
    // Serialize reconnects, refreshes and explicit pair attempts. A failed
    // candidate must never replace an already trusted device on disk.
    let paging = Arc::new(Mutex::new((0u64, None, false, None::<u64>)));
    let commit_paging = paging.clone();
    let commit_reading = reading.clone();
    let commit_selected = selected_id.clone();
    let connect_sending = sending.clone();
    let connect_switching = switching_host.clone();
    let refresh = slint::Timer::default();
    let weak_refresh = ui.as_weak();
    // Keep one explicit pairing ahead of automatic reads of the old host.
    let queued_pair = Arc::new(Mutex::new(None::<String>));
    let refresh_key = pairing_key.clone();
    let refresh_app = app.clone();
    let read_list = move || {
        if let Some(ui) = weak_refresh.upgrade() {
            let key = refresh_key.lock().unwrap().clone();
            if !key.is_empty() && !ui.get_pairing_open() && !ui.get_pairing_busy() {
                ui.invoke_connect_remote(key.into());
            }
        }
    };
    ui.on_catch_up(read_list.clone());
    let mut skipped = false;
    refresh.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(15),
        move || {
            // The widget calls figures old after a minute, so half the pace
            // is enough for it.
            skipped = !skipped && !activity_focused(&refresh_app);
            if !skipped {
                read_list();
            }
        },
    );
    // Older desktops expose the other session kinds only in overview.
    // Fetch it independently so a large overview cannot block phone startup.
    let extras = Arc::new(Mutex::new((
        String::new(),
        Vec::<Session>::new(),
        None::<std::time::Instant>,
        false,
        Value::Null,
    )));
    let app_for_widget = app.clone();
    let live_target = pending_target.clone();
    ui.on_connect_remote(move |code| {
        let code = code.trim().to_owned();
        if code.is_empty() {
            if let Some(ui) = weak.upgrade() {
                ui.set_pairing_notice("Thiếu mã ghép nối".into());
            }
            return;
        }
        let manual = *pairing_key_for_connect.lock().unwrap() != code;
        // A repeated scan or paste must verify the live host without resetting drafts.
        let verify_saved = !manual
            && weak
                .upgrade()
                .is_some_and(|ui| ui.get_pairing_code().trim() == code && ui.get_pairing_open());
        let explicit = manual || verify_saved;
        if manual && let Some(ui) = weak.upgrade() {
            // Never retarget an in-flight mutation, or replay it on a new host.
            if connect_sending.load(Ordering::Acquire)
                || ui.get_picker_busy()
                || ui.get_choosing_file()
            {
                ui.set_pairing_notice("Chờ thao tác hiện tại hoàn tất rồi đổi máy tính".into());
                return;
            }
        }
        if busy.swap(true, Ordering::AcqRel) {
            if explicit
                && let Some(ui) = weak.upgrade()
                && !ui.get_pairing_busy()
            {
                *queued_pair.lock().unwrap() = Some(code);
                ui.set_pairing_busy(true);
                ui.set_pairing_notice("Đang chờ kết nối trước kết thúc…".into());
            }
            return;
        }
        live::LIST_DUE.store(false, Ordering::Release);
        let queued_pair = queued_pair.clone();
        let busy = busy.clone();
        let key = pairing_key_for_connect.clone();
        let pairing_app = pairing_app.clone();
        let target = live_target.clone();
        let weak = weak.clone();
        // The app's process keeps these files.
        let snapshot = stats_snapshot_path.clone().filter(|_| !in_bubble);
        let sessions_cache = sessions_cache_path.clone().filter(|_| !in_bubble);
        let widget = app_for_widget.clone();
        let ahead_app = app_for_widget.clone();
        let extras = extras.clone();
        let extras_ui = extras.clone();
        let commit_paging = commit_paging.clone();
        let commit_reading = commit_reading.clone();
        let commit_selected = commit_selected.clone();
        let notifications = notification_state.clone();
        let final_notifications = notifications.clone();
        let transition = connect_switching.clone();
        if verify_saved && let Some(ui) = weak.upgrade() {
            ui.set_pairing_busy(true);
            ui.set_pairing_notice("Đang kiểm tra kết nối…".into());
        }
        if manual && let Some(ui) = weak.upgrade() {
            transition.store(true, Ordering::Release);
            ui.set_pairing_busy(true);
            ui.set_pairing_code("".into());
            ui.set_pairing_notice("Đang xác minh máy tính mới…".into());
            ui.set_picker_generation(ui.get_picker_generation().wrapping_add(1));
            ui.set_picker_visible(false);
        }
        let list_started = std::time::Instant::now();
        thread::spawn(move || {
            let request = held_list().request(&code);
            let result = peer_request_bounded(
                &code,
                &request,
                std::time::Duration::from_secs(match (explicit, remote::weak()) {
                    (true, _) => 40,
                    (_, true) => 30,
                    _ => 10,
                }),
            )
            .and_then(|reply| held_list().take(&code, reply))
            .and_then(|(reply, differs)| {
                if manual {
                    let pairing_app = pairing_app.clone();
                    let commit_key = key.clone();
                    let commit_code = code.clone();
                    let commit_ui = weak.clone();
                    let commit_target = target.clone();
                    let commit_extras = extras.clone();
                    let commit_snapshot = snapshot.clone();
                    let commit_widget = widget.clone();
                    let commit_notifications = notifications.clone();
                    let (tx, rx) = std::sync::mpsc::sync_channel(1);
                    slint::invoke_from_event_loop(move || {
                        let result = (|| -> Result<(), String> {
                            let ui = commit_ui.upgrade().ok_or("Giao diện đã đóng")?;
                            // Candidate has authenticated and supplied a valid list.
                            // Commit disk + key + all host-dependent UI in one turn.
                            android_upgrade::save_peer(&pairing_app, &commit_code)?;
                            commit_notifications
                                .lock()
                                .unwrap()
                                .reset_host(cache_owner(&commit_code));
                            let peer_changed = {
                                let mut current = commit_key.lock().unwrap();
                                let changed = *current != commit_code;
                                *current = commit_code.clone();
                                changed
                            };
                            if peer_changed {
                                ui.invoke_reset_questions();
                            }
                            mobile_reading::clear();
                            commit_reading.reset(&ui);
                            *commit_selected.lock().unwrap() = String::new();
                            commit_target.lock().unwrap().cancel();
                            let mut state = commit_paging.lock().unwrap();
                            *state = (state.0.wrapping_add(1), None, false, None);
                            drop(state);
                            *commit_extras.lock().unwrap() =
                                (commit_code.clone(), vec![], None, false, Value::Null);
                            ui.set_selected_id("".into());
                            context_window::clear(&ui);
                            ui.set_peer_name("".into());
                            ui.set_selected_title("Chọn một phiên".into());
                            ui.set_catalog_loaded(false);
                            ui.set_sessions(ModelRc::default());
                            ui.set_messages(ModelRc::default());
                            ui.set_history_ready(false);
                            ui.set_history_more(false);
                            ui.set_history_error(false);
                            ui.set_older_error(false);
                            ui.set_session_readonly(true);
                            ui.set_query("".into());
                            ui.set_requests_open(false);
                            ui.set_inspector_open(false);
                            ui.set_request_account(Default::default());
                            ui.set_request_rows(ModelRc::default());
                            account_list::clear(&ui);
                            ui.set_media_viewer_visible(false);
                            ui.set_media_viewer_image(Default::default());
                            ui.set_media_viewer_label("".into());
                            ui.set_picker_generation(ui.get_picker_generation().wrapping_add(1));
                            ui.set_picker_visible(false);
                            ui.set_picker_busy(false);
                            ui.set_picker_error("".into());
                            ui.set_actual_model("".into());
                            ui.set_actual_effort("".into());
                            ui.set_model_name("Model".into());
                            ui.set_effort_name("Effort".into());
                            ui.set_model_choices(ModelRc::default());
                            ui.set_effort_choices(ModelRc::default());
                            ui.invoke_set_catalog("[]".into());
                            ui.invoke_set_draft_owner(cache_owner(&commit_code).into());
                            ui.invoke_reset_cards();
                            pools::show(ui.global(), &[]);
                            ui.invoke_refresh_usage(true);
                            if let Some(path) = commit_snapshot.as_deref() {
                                write_android_stats_snapshot(
                                    path,
                                    &commit_code,
                                    &json!({}),
                                    &[],
                                    "Đang cập nhật máy tính mới",
                                );
                                request_android_widget_update(&commit_widget);
                            }
                            ui.set_paired(true);
                            ui.set_pairing_code("".into());
                            ui.set_pairing_open(false);
                            ui.set_pairing_notice("Đã đổi máy tính ghép nối".into());
                            ui.set_current_view("sessions".into());
                            ui.set_sidebar_collapsed(false);
                            Ok(())
                        })();
                        let _ = tx.send(result);
                    })
                    .map_err(|_| "Không cập nhật được giao diện".to_owned())?;
                    rx.recv()
                        .map_err(|_| "Không cập nhật được ghép nối".to_owned())??;
                }
                if let Some(path) = sessions_cache.as_deref().filter(|_| differs) {
                    write_android_sessions_cache(path, &code, &reply);
                }
                let mut rows = sessions_from_reply(&reply);
                let old_host = reply["chats"]
                    .as_array()
                    .is_some_and(|c| c.iter().all(|r| !r["kind"].is_string()));
                if old_host {
                    let mut cache = extras.lock().unwrap();
                    if cache.0 != code {
                        *cache = (code.clone(), vec![], None, false, Value::Null);
                    }
                    merge_supplemental(&mut rows, cache.1.iter().cloned());
                    session_list::sort(&mut rows);
                    if !cache.3 && cache.2.is_none_or(|at| at.elapsed().as_secs() >= 60) {
                        cache.3 = true;
                        let cache = extras.clone();
                        let code = code.clone();
                        let weak = weak.clone();
                        let target = target.clone();
                        let current = key.clone();
                        let sessions_cache = sessions_cache.clone();
                        thread::spawn(move || {
                            let response = peer_request_bounded(
                                &code,
                                &json!({"action":"overview","page":"sessions"}),
                                std::time::Duration::from_secs(10),
                            );
                            let mut cached = cache.lock().unwrap();
                            if cached.0 != code {
                                return;
                            }
                            cached.3 = false;
                            let Some(mut result) =
                                response.ok().filter(|r| r["sessions"].is_array())
                            else {
                                eprintln!("claudex_native_ui: session overview unavailable");
                                return;
                            };
                            result["chats"] = result["sessions"].take();
                            if let Some(path) = sessions_cache.as_deref() {
                                write_android_sessions_cache(path, &code, &result);
                            }
                            let more: Vec<_> = sessions_from_reply(&result)
                                .into_iter()
                                .filter(|r| r.kind == "CLI" || r.kind == "Agent")
                                .collect();
                            eprintln!(
                                "claudex_native_ui: supplemental sessions={} agents={}",
                                more.len(),
                                more.iter().filter(|s| s.kind == "Agent").count()
                            );
                            cached.1 = more.clone();
                            cached.2 = Some(std::time::Instant::now());
                            drop(cached);
                            let _ = slint::invoke_from_event_loop(move || {
                                let Some(ui) = weak.upgrade() else { return };
                                if *current.lock().unwrap() != code {
                                    return;
                                }
                                let mut rows: Vec<_> = ui
                                    .get_sessions()
                                    .iter()
                                    .filter(|s| s.kind == "Desktop")
                                    .collect();
                                merge_supplemental(&mut rows, more);
                                let latest = cache.lock().unwrap().4.clone();
                                publish_sessions(&ui, rows, &latest, &code, &target);
                            });
                        });
                    }
                }
                // Paint the session list as soon as the cheap `list` request
                // completes.  Metrics and the supplemental overview are
                // independent and can be slow on a cold PeerLink route.  Do
                // not leave a blank screen while those requests finish.
                let early_rows = rows.clone();
                let early_weak = weak.clone();
                let early_target = target.clone();
                let early_key = key.clone();
                let early_code = code.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = early_weak.upgrade() else {
                        return;
                    };
                    if *early_key.lock().unwrap() != early_code {
                        return;
                    }
                    remote::take_list_refresh(&early_code, false);
                    publish_sessions(&ui, early_rows, &Value::Null, &early_code, &early_target);
                    if ui.get_history_error()
                        && ui.get_chat_exposed()
                        && !ui.get_selected_id().is_empty()
                    {
                        ui.invoke_select_session(ui.get_selected_id());
                    }
                    ui.set_connection_status("Đã kết nối".into());
                });
                let metrics = read_metrics(&code).unwrap_or(Value::Null);
                if old_host {
                    let mut cache = extras.lock().unwrap();
                    if cache.0 == code {
                        cache.4 = metrics.clone();
                    }
                }
                apply_activity(&mut rows, &metrics, read_state::reported_unread);
                session_list::sort(&mut rows);
                if let Some(path) = snapshot
                    .as_deref()
                    .filter(|_| metrics.is_object() && metrics.get("error").is_none())
                {
                    write_android_stats_snapshot(path, &code, &metrics, &rows, "Đã kết nối");
                    // Nobody sees the home screen from here; it is brought up
                    // to date on the way out.
                    if !activity_focused(&widget) {
                        request_android_widget_update(&widget);
                    }
                }
                Ok((rows, metrics, old_host))
            });
            let _ = slint::invoke_from_event_loop(move || {
                busy.store(false, Ordering::Release);
                if manual {
                    transition.store(false, Ordering::Release);
                }
                let Some(ui) = weak.upgrade() else { return };
                if explicit {
                    ui.set_pairing_busy(false);
                    if verify_saved && result.is_ok() {
                        ui.set_pairing_code("".into());
                        ui.set_pairing_open(false);
                        ui.set_pairing_notice("Đã xác minh kết nối".into());
                    }
                } else {
                    let next = queued_pair.lock().unwrap().take();
                    if let Some(next) = next {
                        ui.set_pairing_busy(false);
                        if ui.get_pairing_open() || !ui.get_paired() {
                            ui.invoke_connect_remote(next.into());
                            return;
                        }
                    }
                }
                match result {
                    Ok((mut rows, metrics, old_host)) => {
                        if *key.lock().unwrap() != code {
                            return;
                        }
                        if old_host {
                            let extra = extras_ui.lock().unwrap();
                            if extra.0 == *key.lock().unwrap() {
                                rows.retain(|s| s.kind == "Desktop");
                                merge_supplemental(&mut rows, extra.1.iter().cloned());
                                session_list::sort(&mut rows);
                            }
                        }
                        if manual || account_list::empty() || ui.get_current_view() == "accounts" {
                            ui.invoke_refresh_accounts();
                        }
                        if manual
                            || !ui.global::<Usage>().get_ready()
                            || ui.get_current_view() == "stats"
                        {
                            ui.invoke_refresh_usage(manual);
                        }
                        ui.set_paired(true);
                        if manual
                            || ui.get_connection_status().starts_with("Đang khôi phục")
                            || ui.get_connection_status().starts_with("Mất kết nối")
                            || ui
                                .get_connection_status()
                                .starts_with("Đã kết nối · đang cập nhật")
                        {
                            ui.set_connection_status("Đã kết nối".into());
                        }
                        publish_sessions(&ui, rows, &metrics, &code, &target);
                        let final_rows: Vec<_> = ui.get_sessions().iter().collect();
                        if let Ok(mut notifications) = final_notifications.lock() {
                            notifications.observe_final(&final_rows);
                        }
                        if !in_bubble && activity_focused(&ahead_app) {
                            live::AHEAD_DUE.store(true, Ordering::Release);
                        }
                    }
                    // Transport/parse errors can contain sensitive input. Keep
                    // them out of UI/logs and keep the trusted host unchanged.
                    Err(e) if explicit && e.contains("quá thời gian") => ui.set_pairing_notice(
                        "Hết thời gian kết nối. Kiểm tra máy tính và thử lại.".into(),
                    ),
                    Err(_) if explicit => ui.set_pairing_notice(
                        "Không xác minh hoặc lưu được máy tính mới. Kết nối trước vẫn được giữ."
                            .into(),
                    ),
                    Err(_) => {
                        if *key.lock().unwrap() != code {
                            return;
                        }
                        let owner = cache_owner(&code);
                        let connected = LAST_METRICS
                            .lock()
                            .unwrap()
                            .as_ref()
                            .is_some_and(|m| m.confirms_connection(&owner, list_started));
                        if connected {
                            ui.set_connection_status("Đã kết nối · đang cập nhật danh sách".into());
                            refresh_recovered_list(&ui, &code, false);
                        } else {
                            ui.set_connection_status("Mất kết nối · đang tự kết nối lại".into());
                        }
                    }
                }
            });
        });
    });
    if !saved_pairing.is_empty() {
        ui.invoke_connect_remote(saved_pairing.into());
    }
    let weak = ui.as_weak();
    let selected_id_for_select = selected_id.clone();
    let key_for_select = pairing_key.clone();
    // Independent tail cursor. Never replace the history model on refresh:
    // earlier pages and the reader's current scroll anchor must survive.
    let tail_timer = slint::Timer::default();
    let tail_ui = ui.as_weak();
    let tail_page = paging.clone();
    let tail_key = pairing_key.clone();
    let tail_app = app.clone();
    let tail_reading = reading.clone();
    let in_flight = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Every two seconds while a turn runs or was just asked for, else every five.
    let ticks = std::cell::Cell::new(0u8);
    let eager = std::cell::Cell::new(0u8);
    let tick_ui = ui.as_weak();
    let ask_ui = ui.as_weak();
    let ask_app = app.clone();
    let ask_key = pairing_key.clone();
    let ask_again = move || {
        let Some(ui) = ask_ui.upgrade() else { return };
        if !activity_focused(&ask_app) {
            return;
        }
        let thread = if ui.get_chat_exposed() {
            ui.get_selected_id()
        } else {
            Default::default()
        };
        let code = ask_key.lock().unwrap().clone();
        live::ask(&ui, &code, &thread);
    };
    let ask_tick = ask_again.clone();
    let tick_key = pairing_key.clone();
    tail_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(1),
        move || {
            let Some(ui) = tick_ui.upgrade() else { return };
            ask_tick();
            if live::LIST_DUE.load(Ordering::Acquire) {
                ui.invoke_catch_up();
            }
            // What is looked at needs all that a weak network carries.
            if !remote::weak() && live::AHEAD_DUE.swap(false, Ordering::AcqRel) {
                let code = tick_key.lock().unwrap().clone();
                read_ahead(&ui, &code);
            }
            eager.set(if ui.get_turn_active() || !ui.get_outgoing().is_empty() {
                12
            } else {
                eager.get().saturating_sub(1)
            });
            ticks.set(ticks.get() + 1);
            let pace = match (live::told(), eager.get()) {
                (true, _) => 15,
                (false, 0) => 5,
                (false, _) => 2,
            };
            if ticks.get() < pace && !live::CHAT_DUE.load(Ordering::Acquire) {
                return;
            }
            ticks.set(0);
            live::read_chat();
        },
    );
    live::bind(
        Rc::new(move || {
            let Some(ui) = tail_ui.upgrade() else { return };
            mobile_reading::expire();
            if !ui.get_history_ready()
                || !ui.get_chat_exposed()
                || !activity_focused(&tail_app)
                || (!ui.get_outgoing().is_empty() && ui.get_send_error().is_empty())
            {
                return;
            }
            let (generation, _, loading, after) = *tail_page.lock().unwrap();
            if loading || in_flight.swap(true, Ordering::AcqRel) {
                return;
            }
            live::CHAT_DUE.store(false, Ordering::Release);
            let id = ui.get_selected_id().to_string();
            let key = tail_key.lock().unwrap().clone();
            let weak = tail_ui.clone();
            let page = tail_page.clone();
            let watch = (0..ui.get_messages().row_count())
                .rev()
                .take(30)
                .filter_map(|i| ui.get_messages().row_data(i))
                .flat_map(|m| {
                    m.actions
                        .iter()
                        .filter(|r| r.status == "running" && !r.id.is_empty())
                        .map(|r| r.id.to_string())
                        .collect::<Vec<_>>()
                })
                .take(32)
                .collect::<Vec<_>>();
            let busy = in_flight.clone();
            let reading = tail_reading.clone();
            thread::spawn(move || {
                let limit = if remote::weak() { 24 } else { 96 };
                let mut req = json!({"action":"history","thread":id,"session":true,"limit":limit});
                if let Some(pos) = after {
                    req["after"] = json!(pos);
                    if !watch.is_empty() {
                        req["watch"] = json!(watch);
                    }
                }
                let reply = peer_request(&key, &req);
                let _ = slint::invoke_from_event_loop(move || {
                    busy.store(false, Ordering::Release);
                    if after.is_some() && reply.as_ref().is_ok_and(|r| r["more"] == true) {
                        live::CHAT_DUE.store(true, Ordering::Release);
                    }
                    live::chat_read();
                    let Some(ui) = weak.upgrade() else { return };
                    if ui.get_selected_id() != id
                        || !ui.get_chat_exposed()
                        || (!ui.get_outgoing().is_empty() && ui.get_send_error().is_empty())
                    {
                        return;
                    }
                    let Ok(reply) = reply else { return };
                    if reply["thread"] != id {
                        return;
                    }
                    let Some(rows) = reply["messages"].as_array() else {
                        return;
                    };
                    let mut state = page.lock().unwrap();
                    if state.0 != generation || state.2 || state.3 != after {
                        return;
                    }
                    if mobile_reading::generation_changed(&reply) {
                        drop(state);
                        // A replaced rollout invalidates row offsets. Never
                        // ACK its revision over retained rows from the old one.
                        ui.set_history_ready(false);
                        read_state::forget(&id);
                        reading.select(&ui, &id, true);
                        ui.invoke_select_session(id.into());
                        return;
                    }
                    apply_history_activity(&ui, &reply);
                    let mut cursor = after;
                    for row in rows {
                        let Some(pos) = row["pos"].as_u64() else {
                            return;
                        };
                        if cursor.is_some_and(|v| pos <= v) {
                            return;
                        }
                        cursor = Some(pos);
                    }
                    state.3 = cursor;
                    if after.is_none() && reply["more"] == true {
                        state.1 = rows.first().and_then(|r| r["pos"].as_u64());
                    }
                    drop(state);
                    let model = ui.get_messages();
                    for input in reply["updates"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(display::wire)
                    {
                        let mut patch = display::message(input);
                        patch.update = true;
                        display::append(&model, &patch);
                    }
                    let mut has_media = false;
                    let mut added = 0;
                    for m in messages_from_reply(&reply) {
                        has_media |= m.media.row_count() > 0;
                        added += i32::from(display::arrive(&model, m));
                    }
                    composer::settle(&ui);
                    if after.is_some() {
                        ui.global::<Motion>().set_appending(added);
                    }
                    reading.model_changed(&ui);
                    mobile_reading::remember_generation(&reply);
                    if reply["more"] != true {
                        read_state::loaded(&id, reply["session"]["read_revision"].clone());
                    }
                    if has_media {
                        ui.invoke_hydrate_media();
                    }
                });
            });
        }),
        Rc::new(ask_again),
    );
    let page_state = paging.clone();
    let page_key = key_for_select.clone();
    let page_ui = ui.as_weak();
    let page_reading = reading.clone();
    ui.on_chat_scrolled(move |y| {
        let Some(ui) = page_ui.upgrade() else { return };
        if ui.get_older_error()
            || -y > (ui.get_chat_visible() * 1.5).max(480.)
            || (ui.get_follow_end() && ui.get_chat_height() > ui.get_chat_visible())
        {
            return;
        }
        let (_, before, busy, _) = *page_state.lock().unwrap();
        if before.is_some() && !busy {
            let key = page_key.lock().unwrap().clone();
            load_page(
                &ui,
                key,
                ui.get_selected_id().to_string(),
                before,
                page_state.clone(),
                page_reading.clone(),
            );
        }
    });
    let selection_target = pending_target.clone();
    let list_app = (in_bubble && !one_chat).then(|| app.clone());
    ui.on_select_session(move |index| {
        let Some(ui_now) = weak.upgrade() else { return };
        let Some(session) = session_list::openable(&ui_now, &index) else {
            return;
        };
        // Every chat has a bubble of its own; that of the list keeps the list.
        if let Some(app) = &list_app
            && android_bubble::open(app, Some((session.id.as_str(), session.title.as_str())))
        {
            return;
        }
        selection_target.lock().unwrap().cancel();
        ui_now.set_destination("".into());
        let code = key_for_select.lock().map(|v| v.clone()).unwrap_or_default();
        if code.trim().is_empty() {
            ui_now.set_connection_status("Chưa ghép nối".into());
            return;
        }
        let id = session.id.to_string();
        let owner = cache_owner(&code);
        let (_, before, _, after) = *paging.lock().unwrap();
        // The current committed model is safe even if an older request is
        // pending: changing the generation below rejects its late reply.
        mobile_reading::save(&ui_now, &owner, before, after);
        let notice = ui_now.get_notice_tail();
        let restore_before = reading.select(&ui_now, &id, notice);
        // Remove, rather than clone, retained models. Only the current page
        // plus the bounded inactive cache can own decoded image allocations.
        let cached = mobile_reading::take(&owner, &id).filter(|_| !notice);
        if cached.is_none() && restore_before.is_some() {
            // An evicted/expired transcript cannot satisfy its saved anchor.
            // Open a real canonical tail instead of applying old geometry to
            // unrelated rows or replaying an unbounded number of requests.
            reading.select(&ui_now, &id, true);
        }
        if let Ok(mut selected) = selected_id_for_select.lock() {
            *selected = id.clone();
        }
        ui_now.set_sidebar_collapsed(true);
        ui_now.set_history_ready(false);
        ui_now.set_history_more(false);
        ui_now.set_anchor_height(0.);
        read_state::forget(id.as_str());
        ui_now.set_messages(ModelRc::default());
        ui_now.set_session_readonly(!(session.control || session.reconnecting));
        ui_now.set_selected_title(session.title.clone());
        ui_now.set_selected_id(id.clone().into());
        context_window::clear(&ui_now);
        ui_now.set_history_error(false);
        ui_now.set_older_error(false);
        ui_now.invoke_open_draft(id.clone().into());
        if !ui_now.get_session_readonly() {
            ui_now.invoke_read_settings();
        } else {
            ui_now.set_picker_visible(false);
        }
        ui_now.set_connection_status("Đang đọc lịch sử…".into());
        if let Some(page) = cached {
            mobile_reading::set_generation(Some(page.generation));
            let mut state = paging.lock().unwrap();
            *state = (
                state.0.wrapping_add(1),
                page.before,
                false,
                Some(page.after),
            );
            drop(state);
            reading.loaded(page.before.unwrap_or(0));
            ui_now.set_messages(page.messages);
            composer::stand_again(&ui_now);
            reading.model_changed(&ui_now);
            ui_now.set_history_more(page.before.is_some());
            ui_now.set_history_ready(true);
            reading.restore_ready(&ui_now);
            ui_now.invoke_hydrate_media();
            // No cached read revision is retained or acknowledged. The live
            // guarded tail poll refreshes this authoritative prior snapshot.
            ui_now.set_connection_status("Đang cập nhật lịch sử…".into());
            mobile_reading::prefetch(&ui_now);
            live::CHAT_DUE.store(true, Ordering::Release);
            live::chat_read();
        } else {
            mobile_reading::set_generation(None);
            load_page(&ui_now, code, id, None, paging.clone(), reading.clone());
        }
    });
    // The UI event loop starts only after the callbacks have been registered.
    // Consume a cached target once. Otherwise the first live list resolves it.
    if let Some(target) = notification_target_for_deeplink
        && ui
            .get_sessions()
            .iter()
            .any(|row| row.id.as_str() == target)
    {
        ui.invoke_reveal_notice(target.into());
    }
    let choice = Rc::new(std::cell::RefCell::new(None::<(slint::SharedString, bool)>));
    let avatar_choice = choice.clone();
    let weak = ui.as_weak();
    let avatar_app = app.clone();
    ui.on_choose_avatar(move || {
        let Some(ui) = weak.upgrade() else { return };
        let id = avatar::acted(&ui);
        if id.is_empty() || ui.get_choosing_file() || ui.get_avatar_busy() {
            return;
        }
        match android_files::select(&avatar_app, true) {
            Ok(()) => {
                ui.set_choosing_file(true);
                *avatar_choice.borrow_mut() = Some((id, true));
            }
            Err(_) => ui.set_avatar_error("Không mở được bộ chọn ảnh".into()),
        }
    });
    let choosing = choice.clone();
    let weak = ui.as_weak();
    let picker_app = app.clone();
    ui.on_choose_file(move |photos| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        if id.is_empty() || ui.get_choosing_file() {
            return;
        }
        match android_files::select(&picker_app, photos) {
            Ok(()) => {
                ui.set_choosing_file(true);
                *choosing.borrow_mut() = Some((id, false));
            }
            Err(_) => ui.set_attachment_notice("Không mở được bộ chọn tệp".into()),
        }
    });
    let (weak, chosen) = (ui.as_weak(), ui.as_weak());
    i_slint_backend_android_activity::set_reading_menu(
        i_slint_backend_android_activity::ReadingMenu {
            reply: Box::new(move || {
                let ui = weak.upgrade()?;
                let covered = ui.get_turn_menu()
                    || ui.get_picker_visible()
                    || ui.get_goal_visible()
                    || ui.get_media_viewer_visible();
                let reply = ui.global::<TextFocus>().get_can_reply();
                (!covered).then(|| if reply { "Trả lời" } else { "" }.to_owned())
            }),
            chosen: Box::new(move |what| {
                let Some(ui) = chosen.upgrade() else { return };
                let focus = ui.global::<TextFocus>();
                focus.set_asked(what.into());
                focus.set_asks(focus.get_asks().wrapping_add(1));
            }),
        },
    );
    let weak = ui.as_weak();
    ui.on_sync_composer(|field| {
        let rect = field.slot;
        i_slint_backend_android_activity::set_composer(
            field.session.as_str(),
            field.body.as_str(),
            field.hint.as_str(),
            [rect.left, rect.top, rect.w, rect.h],
            [field.ink, field.muted],
            field.ack,
            field.focus_request,
        );
    });
    i_slint_backend_android_activity::on_composer(move |event| {
        use i_slint_backend_android_activity::ComposerEvent;
        let Some(ui) = weak.upgrade() else { return };
        match event {
            ComposerEvent::Touched => ui.invoke_native_touched(),
            ComposerEvent::Edited(id, value, seq) => {
                ui.invoke_native_edited(id.into(), value.into(), seq)
            }
        }
    });
    let weak = ui.as_weak();
    let paste_targets = std::cell::RefCell::new(std::collections::HashMap::new());
    i_slint_backend_android_activity::on_pasted(move |event| {
        use i_slint_backend_android_activity::PasteEvent;
        let Some(ui) = weak.upgrade() else {
            if let PasteEvent::File(_, Some(path)) = event {
                let _ = std::fs::remove_file(&path);
                let _ = path.parent().map(std::fs::remove_dir);
            }
            return;
        };
        match event {
            PasteEvent::Started(operation) => {
                paste_targets
                    .borrow_mut()
                    .insert(operation, (ui.get_selected_id(), ui.get_accepts_paste()));
            }
            PasteEvent::Finished(operation) => {
                paste_targets.borrow_mut().remove(&operation);
            }
            PasteEvent::File(operation, file) => {
                // The paste menu can still be closing here. It must not silently eat a copy.
                // Bind to the original chat, and keep read-only/sending/covered views protected.
                let ready = paste_targets
                    .borrow()
                    .get(&operation)
                    .is_some_and(|(id, allowed)| {
                        *allowed && !id.is_empty() && *id == ui.get_selected_id()
                    })
                    && ui.get_accepts_paste();
                match file {
                    Some(path) if ready && ui.get_draft_files().row_count() < 6 => {
                        ui.invoke_attach_path(
                            ui.get_selected_id(),
                            path.to_string_lossy().into_owned().into(),
                        );
                    }
                    Some(path) => {
                        let _ = std::fs::remove_file(&path);
                        let _ = path.parent().map(std::fs::remove_dir);
                        ui.set_attachment_notice(
                            if ready {
                                "Tối đa 6 tệp mỗi tin"
                            } else {
                                "Chưa thêm được tệp. Hãy mở ô nhắn của chat cần gửi rồi dán lại."
                            }
                            .into(),
                        );
                    }
                    None => ui.set_attachment_notice(
                        "Không đọc được tệp vừa dán. Hãy sao chép lại hoặc chọn từ thư viện."
                            .into(),
                    ),
                }
            }
        }
    });
    let file_timer = slint::Timer::default();
    let weak = ui.as_weak();
    let picker_app = app.clone();
    file_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(500),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if !ui.get_choosing_file() {
                return;
            }
            let result = android_files::poll(&picker_app);
            if matches!(result, Ok(None)) {
                return;
            }
            ui.set_choosing_file(false);
            let Some((id, is_avatar)) = choice.borrow_mut().take() else {
                return;
            };
            if is_avatar {
                match result {
                    Ok(Some(path)) => avatar::save(&ui, id.to_string(), Some(path)),
                    Err(e) if e != "cancelled" => {
                        ui.set_avatar_error("Không đọc được ảnh đã chọn".into())
                    }
                    _ => {}
                }
                return;
            }
            match result {
                Ok(Some(path)) => {
                    ui.invoke_attach_path(id, path.to_string_lossy().into_owned().into())
                }
                Err(e) if e != "cancelled" => {
                    ui.set_attachment_notice("Không đọc được tệp đã chọn".into())
                }
                _ => {}
            }
        },
    );
    let weak = ui.as_weak();
    let pairing_key_for_send = pairing_key.clone();
    let selected_id_for_send = selected_id.clone();
    let send_transition = switching_host.clone();
    ui.on_send_message(move |text| {
        let text = text.trim().to_owned();
        let code = pairing_key_for_send
            .lock()
            .ok()
            .map(|v| v.clone())
            .unwrap_or_default();
        let thread = selected_id_for_send
            .lock()
            .ok()
            .map(|v| v.clone())
            .unwrap_or_default();
        if code.is_empty() || thread.is_empty() {
            if let Some(ui) = weak.upgrade() {
                ui.set_connection_status("Chưa chọn phiên đã ghép nối".into());
            }
            return;
        }
        let Some(ui) = weak.upgrade() else { return };
        if !ui.get_history_ready()
            || send_transition.load(Ordering::Acquire)
            || sending.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let text = composer::wire_text(&ui, &text);
        if !ui.invoke_begin_send(thread.clone().into(), text.clone().into()) {
            sending.store(false, Ordering::Release);
            return;
        }
        let weak = weak.clone();
        let sending = sending.clone();
        let paths = ui
            .get_draft_files()
            .iter()
            .map(|f| std::path::PathBuf::from(f.path.as_str()))
            .collect::<Vec<_>>();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let state = peer_request(&code, &json!({"action":"state","thread":thread}))?;
                if let Some(error) = state["error"].as_str() {
                    return Err(error.to_owned());
                }
                let epoch = state["epoch"]
                    .as_str()
                    .ok_or("Phiên đã thay đổi, hãy tải lại")?;
                let files = upload::upload(&code, &thread, &paths)?;
                let operation = uuid::Uuid::new_v4().to_string();
                let reply = peer_request(
                    &code,
                    &json!({
                        "action":"send", "thread":thread, "epoch":epoch,
                        "goal":state["goal"], "operation":operation, "text":text,"files":files
                    }),
                );
                // A dropped transport response does not imply that the message was lost.
                // Ask for the original operation only, never submit the text a second time.
                let result = |v: &serde_json::Value| {
                    if v["thread"] != thread || v["operation"] != operation {
                        return None;
                    }
                    match v["receipt"].as_str() {
                        Some("accepted") => Some(Ok(operation.clone())),
                        Some("rejected") => Some(Err(v["error"]
                            .as_str()
                            .unwrap_or("Máy tính từ chối gửi tin.")
                            .to_string())),
                        _ => None,
                    }
                };
                if let Some(r) = reply.as_ref().ok().and_then(result) {
                    return r;
                }
                for ms in [250, 1250] {
                    thread::sleep(std::time::Duration::from_millis(ms));
                    if let Ok(receipt) = peer_request(
                        &code,
                        &json!({"action":"receipt","thread":thread,"operation":operation}),
                    ) {
                        if let Some(r) = result(&receipt) {
                            return r;
                        }
                        // The computer answered with why, and knows of no such
                        // message: it was never given to anybody.
                        if receipt["operation"] == operation
                            && receipt["receipt"].is_null()
                            && let Ok(reply) = &reply
                            && let Some(why) = reply["error"].as_str()
                        {
                            return Err(why.to_owned());
                        }
                    }
                }
                let detail = reply
                    .as_ref()
                    .ok()
                    .and_then(|v| v["error"].as_str())
                    .unwrap_or("Chưa xác nhận được tin nhắn.");
                Err(if detail.contains("Kiểm tra") {
                    detail.to_owned()
                } else {
                    format!("{detail} Kiểm tra lịch sử trước khi gửi lại.")
                })
            })();
            let _ = slint::invoke_from_event_loop(move || {
                sending.store(false, Ordering::Release);
                if let Some(ui) = weak.upgrade() {
                    let (message, error) = match result {
                        Ok(id) => (id, String::new()),
                        Err(error) => (String::new(), error),
                    };
                    ui.invoke_finish_send(thread.into(), message.into(), error.into());
                }
            });
        });
    });
    android_media::bind(&ui, media_client.clone(), pairing_key.clone());
    slash::bind(&ui);
    selection::bind(&ui);
    {
        let (owner, client, key) = (
            pairing_key.clone(),
            media_client.clone(),
            pairing_key.clone(),
        );
        tool_details::bind(
            &ui,
            true,
            Arc::new(move |thread, source| {
                let code = owner.lock().map_err(|_| "Chưa ghép nối")?.clone();
                let pos: u64 = source.parse().map_err(|_| "Không có chi tiết")?;
                let request =
                    serde_json::json!({"action":"action_detail","thread":thread,"pos":pos});
                let reply =
                    peer_request_bounded(&code, &request, std::time::Duration::from_secs(20))?;
                if let Some(error) = reply["error"].as_str() {
                    return Err(error.to_owned());
                }
                if reply["thread"] != thread || reply["pos"] != pos {
                    return Err("Máy tính trả về nhầm thao tác".into());
                }
                Ok(reply)
            }),
            Arc::new(move |reference| {
                let code = key.lock().ok()?.clone();
                client.detail_picture(&code, reference)
            }),
        );
    }
    let weak = ui.as_weak();
    ui.on_close_media(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_media_viewer_visible(false);
        }
    });
    if let Some(id) = cached_target {
        ui.invoke_reveal_notice(id.into());
    }
    eprintln!("claudex_native_ui: entering event loop");
    let result = ui.run();
    eprintln!("claudex_native_ui: event loop returned: {:?}", result);
    result.expect("native UI event loop");
}
