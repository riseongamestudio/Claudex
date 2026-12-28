//! Opening, renaming, archiving and deleting chats, Codex's and Claude's.
use crate::{App, ChatPlace};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{rc::Rc, sync::Arc, time::Duration};

/// How many folders are offered for each app.
#[cfg(any(windows, target_os = "macos"))]
const OFFERED: usize = 12;

#[cfg(any(windows, target_os = "macos"))]
const NO_PROJECT: &str = ".claudex-no-project";

#[cfg(any(windows, target_os = "macos"))]
fn no_project(folder: &str) -> bool {
    let name = folder.rsplit(['/', '\\']).find(|part| !part.is_empty());
    name.is_some_and(|name| name.to_ascii_lowercase().starts_with("scratch-"))
        || std::path::Path::new(folder).join(NO_PROJECT).is_file()
}

/// The folders chats have worked in, latest first, each once.
#[cfg(any(windows, target_os = "macos"))]
fn gathered(chats: impl Iterator<Item = (String, String)>, there: impl Fn(&str) -> bool) -> Value {
    let mut seen = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for (folder, title) in chats {
        let folder = folder.strip_prefix(r"\\?\").unwrap_or(&folder);
        if folder.is_empty()
            || no_project(folder)
            || !seen.insert(folder.to_lowercase())
            || !there(folder)
        {
            continue;
        }
        let name = folder.rsplit(['/', '\\']).find(|part| !part.is_empty());
        rows.push(json!({"path":folder,"name":name.unwrap_or(folder),"title":title}));
        if rows.len() == OFFERED {
            break;
        }
    }
    json!(rows)
}

#[cfg(any(windows, target_os = "macos"))]
pub fn places() -> Value {
    let there = |folder: &str| std::path::Path::new(folder).is_dir();
    let mut claude = crate::data::claude::sessions();
    claude.sort_by_key(|row| std::cmp::Reverse(row.updated));
    let claude = claude
        .into_iter()
        .filter(|row| row.desktop_id.is_some())
        .map(|row| (row.cwd, row.title));
    json!({"codex":gathered(crate::data::chat_folders().into_iter(), there),
        "claude":gathered(claude, there)})
}

/// A folder of its own for either app's chat that belongs to no project.
/// The marker keeps it out of the project picker on subsequent chats.
#[cfg(any(windows, target_os = "macos"))]
pub fn fresh_folder(text: &str) -> Result<String, String> {
    let home = std::env::home_dir().ok_or("Không thấy thư mục người dùng")?;
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let parent = home.join("Documents").join("Codex").join(day);
    std::fs::create_dir_all(&parent).map_err(|_| "Không tạo được thư mục cho chat")?;
    fresh_folder_in(&parent, text)
}
#[cfg(any(windows, target_os = "macos"))]
fn fresh_folder_in(parent: &std::path::Path, text: &str) -> Result<String, String> {
    let name = slug(text);
    for n in 1..100 {
        let name = if n == 1 {
            name.clone()
        } else {
            format!("{name}-{n}")
        };
        let folder = parent.join(name);
        match std::fs::create_dir(&folder) {
            Ok(()) => {
                if std::fs::write(folder.join(NO_PROJECT), "").is_err() {
                    let _ = std::fs::remove_dir(&folder);
                    return Err("Không tạo được thư mục cho chat".into());
                }
                return Ok(folder.to_string_lossy().into_owned());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => break,
        }
    }
    Err("Không tạo được thư mục cho chat".into())
}
#[cfg(any(windows, target_os = "macos"))]
fn slug(text: &str) -> String {
    let plain = crate::session_list::plain(text);
    let words = plain.split(|c: char| !c.is_ascii_alphanumeric());
    let mut name = String::new();
    for word in words.filter(|word| !word.is_empty()).take(6) {
        if name.len() + word.len() > 40 {
            break;
        }
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(word);
    }
    // Windows keeps some short names for itself.
    if name.len() < 5 {
        format!("chat-{name}").trim_end_matches('-').into()
    } else {
        name
    }
}

type Rpc = Arc<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;

fn ask(rpc: &Rpc, body: &Value) -> Result<Value, String> {
    let reply = rpc(body)?;
    match reply["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(reply),
    }
}

fn offered(rows: &Value) -> ModelRc<ChatPlace> {
    let rows = rows.as_array().into_iter().flatten().map(|row| {
        let field = |key: &str| row[key].as_str().unwrap_or_default().into();
        ChatPlace {
            path: field("path"),
            name: field("name"),
            title: field("title"),
        }
    });
    ModelRc::from(Rc::new(VecModel::from(rows.collect::<Vec<_>>())))
}

/// Reads the list anew after a change, rather than at its next turn: soon, and
/// once more for a computer that was still showing what it had just read.
fn catch_up(ui: &App) {
    for wait in [500, 3000] {
        let ui = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(wait), move || {
            if let Some(ui) = ui.upgrade() {
                ui.invoke_catch_up();
            }
        });
    }
}

/// Goes to a chat once the list has it, which takes a moment for a new one.
fn go_when_listed(ui: slint::Weak<App>, id: String, tries: u32) {
    let Some(app) = ui.upgrade() else { return };
    if app.get_sessions().iter().any(|row| row.id == id.as_str()) {
        app.invoke_select_session(id.into());
        app.invoke_show_chat();
    } else if tries > 0 {
        slint::Timer::single_shot(Duration::from_millis(500), move || {
            go_when_listed(ui, id, tries - 1);
        });
    }
}

pub fn bind(app: &App, rpc: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static) {
    let rpc: Rpc = Arc::new(rpc);
    let (weak, call) = (app.as_weak(), rpc.clone());
    app.on_load_chat_places(move || {
        let (weak, call) = (weak.clone(), call.clone());
        std::thread::spawn(move || {
            let reply = ask(&call, &json!({"action":"chat_places"}));
            let _ = weak.upgrade_in_event_loop(move |ui| match reply {
                Ok(reply) => {
                    ui.set_codex_places(offered(&reply["codex"]));
                    ui.set_claude_places(offered(&reply["claude"]));
                }
                Err(_) => ui.set_new_chat_error("Không đọc được danh sách thư mục".into()),
            });
        });
    });
    let (weak, call) = (app.as_weak(), rpc.clone());
    app.on_start_chat(move |claude, folder, text| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_new_chat_busy() {
            return;
        }
        ui.set_new_chat_busy(true);
        ui.set_new_chat_error("".into());
        let body = json!({"action":"chat_new","operation":uuid::Uuid::new_v4().to_string(),
            "claude":claude,"folder":folder.as_str(),"text":text.as_str()});
        let (weak, call) = (weak.clone(), call.clone());
        std::thread::spawn(move || {
            let reply = ask(&call, &body);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_new_chat_busy(false);
                match reply {
                    Ok(reply) => {
                        ui.set_new_chat_open(false);
                        ui.set_new_chat_text("".into());
                        catch_up(&ui);
                        let id = reply["created"].as_str().unwrap_or_default().to_owned();
                        if !id.is_empty() {
                            go_when_listed(ui.as_weak(), id, 40);
                        }
                    }
                    Err(error) => ui.set_new_chat_error(error.into()),
                }
            });
        });
    });
    let weak = app.as_weak();
    app.on_change_chat(move |action, name| {
        let Some(ui) = weak.upgrade() else { return };
        let id = crate::avatar::acted(&ui).to_string();
        let listed = !ui.get_acted_id().is_empty();
        if id.is_empty() || ui.get_turn_busy() {
            return;
        }
        ui.set_turn_busy(true);
        ui.set_turn_error("".into());
        let body = json!({"action":format!("chat_{action}"),"thread":id,"name":name.as_str(),
            "operation":uuid::Uuid::new_v4().to_string()});
        let (weak, call) = (weak.clone(), rpc.clone());
        std::thread::spawn(move || {
            let reply = ask(&call, &body);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_turn_busy(false);
                if reply.is_ok() {
                    catch_up(&ui);
                }
                // The menu may be about another chat by now.
                let shown = crate::avatar::acted(&ui) == id.as_str();
                match reply {
                    // Not done yet, so the chat stays open.
                    Ok(reply) if reply["asking"] == true => {
                        if shown {
                            ui.set_turn_error(
                                "Claude Desktop đang chờ bạn đồng ý trên máy tính.".into(),
                            );
                        }
                    }
                    Ok(_) => {
                        if shown {
                            ui.set_turn_menu(false);
                        }
                        // Another chat stays open, and so does the list.
                        if action == "rename" || ui.get_selected_id() != id.as_str() {
                        } else if listed {
                            show_none(&ui);
                        } else {
                            ui.invoke_leave_chat();
                            // A phone is back at its list. A computer shows both,
                            // and had the chat that is gone still open.
                            if !ui.get_mobile_layout() && ui.get_selected_id() == id.as_str() {
                                show_none(&ui);
                            }
                        }
                    }
                    Err(error) if shown => ui.set_turn_error(error.into()),
                    Err(_) => {}
                }
            });
        });
    });
}

/// As before any chat was opened.
fn show_none(ui: &App) {
    ui.set_selected_id("".into());
    ui.set_selected_title("".into());
    ui.set_messages(Default::default());
    ui.set_history_ready(false);
    ui.set_history_more(false);
    ui.set_history_error(false);
    ui.set_older_error(false);
    ui.set_session_readonly(true);
    ui.set_picker_visible(false);
    crate::context_window::clear(ui);
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    #[test]
    fn a_folder_is_offered_once_under_its_latest_chat() {
        let chats = [
            (r"\\?\C:\Work\App", "Mới"),
            (r"c:\work\app", "Cũ"),
            ("/home/me/site/", "Trang"),
            ("/gone", "Mất"),
        ];
        let chats = chats.map(|(folder, title)| (folder.to_owned(), title.to_owned()));
        let rows = gathered(chats.into_iter(), |folder| folder != "/gone");
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert_eq!(
            rows[0],
            json!({"path":r"C:\Work\App","name":"App","title":"Mới"})
        );
        assert_eq!(rows[1]["name"], "site");
    }
    #[test]
    fn a_folder_is_named_after_the_first_words() {
        assert_eq!(
            slug("Sửa lỗi đăng nhập, rồi chạy test giúp mình"),
            "sua-loi-dang-nhap-roi-chay"
        );
        assert_eq!(slug("con"), "chat-con");
        assert_eq!(slug("…"), "chat");
    }

    #[test]
    fn scratch_chats_are_not_offered_as_projects() {
        let chats = [
            ("/tmp/scratch-2026-12-25-8d1c41", "Chat riêng"),
            (r"C:\Chats\Scratch-2026-12-26-123abc\", "Chat khác"),
            ("/work/ABook", "Sách"),
        ];
        let rows = gathered(
            chats
                .into_iter()
                .map(|(folder, title)| (folder.into(), title.into())),
            |_| true,
        );
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["name"], "ABook");
    }

    #[test]
    fn a_fresh_chat_stays_out_of_projects_and_never_reuses_a_folder() {
        let parent = std::env::temp_dir().join(format!("claudex-chat-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&parent).unwrap();
        let first = fresh_folder_in(&parent, "Trò chuyện riêng").unwrap();
        let next = fresh_folder_in(&parent, "Trò chuyện riêng").unwrap();
        assert_ne!(first, next);
        assert!(std::path::Path::new(&first).join(NO_PROJECT).is_file());
        let rows = gathered(
            [(first.clone(), "Một".into()), (next.clone(), "Hai".into())].into_iter(),
            |_| true,
        );
        assert!(rows.as_array().unwrap().is_empty());
        for folder in [&first, &next] {
            std::fs::remove_file(std::path::Path::new(folder).join(NO_PROJECT)).unwrap();
            std::fs::remove_dir(folder).unwrap();
        }
        std::fs::remove_dir(parent).unwrap();
    }
}
