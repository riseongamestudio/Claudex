use crate::{
    history::{self, Res},
    relay,
};
use cockdex_sync::{Credential, serve};
use serde_json::{Value, json};
use std::{
    net::{SocketAddr, TcpListener},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};
use uuid::Uuid;

pub struct Host {
    pub addr: SocketAddr,
    pub code: String,
    stop: Arc<AtomicBool>,
}
impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
pub fn start(addr: SocketAddr, key: Credential) -> Res<Host> {
    let sock = TcpListener::bind(addr).map_err(|e| e.to_string())?;
    let addr = sock.local_addr().map_err(|e| e.to_string())?;
    sock.set_nonblocking(true).map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let result = Host {
        addr,
        code: key.code(),
        stop: stop.clone(),
    };
    let busy = Arc::new(AtomicUsize::new(0));
    thread::spawn(move || {
        while !stop.load(Ordering::Acquire) {
            let (stream, _) = match sock.accept() {
                Ok(v) => v,
                Err(_) => {
                    thread::sleep(Duration::from_millis(30));
                    continue;
                }
            };
            if busy.load(Ordering::SeqCst) >= 6 {
                continue;
            }
            busy.fetch_add(1, Ordering::SeqCst);
            let slot = Slot(busy.clone());
            let key = key.clone();
            let stop = stop.clone();
            thread::spawn(move || {
                let _slot = slot;
                let fixture = std::env::args().any(|a| a == "--sync-fixture");
                let outcome = serve(
                    stream,
                    |id| {
                        if fixture {
                            eprintln!("fixture_id_match={}", id == key.id);
                        }
                        if id == key.id { Some(key) } else { None }
                    },
                    |v| {
                        if stop.load(Ordering::Acquire) {
                            return json!({"error":"Đã ngắt kết nối"});
                        }
                        if fixture {
                            eprintln!("fixture_authenticated=true");
                        }
                        answer(&v)
                    },
                );
                if fixture {
                    if let Err(reason) = outcome {
                        eprintln!("fixture_transport={reason}")
                    }
                }
            });
        }
    });
    Ok(result)
}
pub fn answer(v: &Value) -> Value {
    dispatch(v).unwrap_or_else(|e| {
        let rejected = match (v["thread"].as_str(), operation(v)) {
            (Some(id), Ok(op)) => relay::receipt(id, op)
                .is_ok_and(|s| matches!(s.as_deref(), None | Some("rejected"))),
            _ => false,
        };
        json!({"error":e,"rejected":rejected})
    })
}
pub fn dispatch(v: &Value) -> Res<Value> {
    let op = v["action"].as_str().ok_or("Thiếu thao tác")?;
    if op == "metrics" {
        let mut stats = crate::monitor::mobile();
        if v["watch_accounts"] == true {
            stats["account_revision"] = json!(crate::accounts::change_token());
        }
        return Ok(stats);
    }
    if op == "recovery_log" {
        // Only a paired phone can reach dispatch. Keep operation IDs, errors,
        // turn IDs and message content off this read-only surface.
        let entries = crate::preferences::recovery_entries()
            .map_err(|_| "Chưa đọc được nhật ký khôi phục.")?;
        let (enabled, health) = match crate::services::retry_health() {
            Some((enabled, issue)) => (Some(enabled), Some(issue)),
            None => (None, None),
        };
        return Ok(json!({"entries":entries,"enabled":enabled,"health":health}));
    }
    if op == "overview" {
        return crate::accounts::mobile_overview(
            v["page"].as_str().unwrap_or(""),
            v["days"].as_i64().unwrap_or(7),
        );
    }
    if op == "accounts"
        && let (Some(id), Some(t), Some(k)) = (
            v["account"].as_str(),
            v["before_stamp"].as_i64(),
            v["before_id"].as_i64(),
        )
    {
        return crate::accounts::mobile_page(id, t, k);
    }
    if op == "accounts" {
        return crate::accounts::mobile(v["account"].as_str().map(str::to_owned));
    }
    let chats = history::list(&history::home())?;
    if op == "notices" {
        return crate::mobile_notices::poll(&chats, v["cursor"].as_str().unwrap_or(""));
    }
    if op == "list" {
        return Ok(
            json!({"chats":chats.iter().map(|c|json!({"id":c.id,"name":c.name,"updated":c.updated})).collect::<Vec<_>>()}),
        );
    }
    let id = v["thread"].as_str().ok_or("Thiếu phiên")?;
    // Session cards are read-only and resolve only indexed, unarchived rollout
    // files under the Codex sessions root. Never accept a phone-supplied path.
    let session_read =
        v["session"] == true && matches!(op, "history" | "photo" | "detail" | "video");
    let chat = if session_read {
        crate::accounts::local_source(id).ok_or("Phiên không còn khả dụng")?
    } else {
        chats
            .iter()
            .cloned()
            .find(|c| c.id == id)
            .ok_or("Phiên không còn khả dụng")?
    };
    let chat = if let Some(agent) = v["agent"]
        .as_str()
        .filter(|_| matches!(op, "history" | "photo" | "detail" | "video"))
    {
        crate::status::child(id, agent)?
    } else {
        chat
    };
    match op {
        "agents" | "timers" | "requests" | "goal_info" => Ok(
            json!({"rows":crate::status::report(id,match op{"agents"=>0,"timers"=>1,"requests"=>2,_=>3})?}),
        ),
        "questions" => crate::questions::mobile_read(id),
        "answer" => crate::questions::mobile_answer(
            id,
            v["signature"].as_str().ok_or("Thiếu mã câu hỏi")?,
            &v["response"],
        ),
        "upload" => crate::incoming::upload(id, v),
        "upload_status" => crate::incoming::upload_status(id, v),
        "video" => {
            let pos = v["pos"].as_u64().ok_or("Thiếu vị trí")?;
            let index = v["index"]
                .as_u64()
                .filter(|n| *n < 256)
                .ok_or("Thiếu vị trí tệp")? as usize;
            // No caller paths. The helper revalidates a genuine user attachment
            // and permits only this thread's received files or ScreenSketch.
            let data = crate::attachments::read_video_for_phone(chat.path, pos, index, &chat.id)?;
            Ok(json!({"video":data}))
        }
        "photo" | "detail" => {
            let pos = v["pos"].as_u64().ok_or("Thiếu vị trí")?;
            if op == "photo" {
                let first = v["first"].as_u64().unwrap_or(0) as usize;
                let (images, next) = crate::attachments::read_images(chat.path, pos, first)?;
                return Ok(json!({"images": images, "next": next}));
            }
            let row = history::at(&chat.path, pos)?;
            let tool = row.tool.ok_or("Không có thao tác")?;
            // As on desktop, these rows are complete in the input record.
            let (output, image) = if matches!(tool.kind, "patch" | "peer" | "sleep") {
                (String::new(), None)
            } else {
                crate::activity::output(chat.path, pos, &tool.call).unwrap_or_else(|e| (e, None))
            };
            Ok(
                json!({"kind":tool.kind,"title":tool.title,"detail":row.text,"output":output,"image":image}),
            )
        }
        "history" => {
            let query = v["query"].as_str().unwrap_or("");
            if query.len() > 1200 {
                return Err("Từ khóa quá dài".into());
            }
            let count = v["limit"].as_u64().unwrap_or(40).clamp(1, 500) as usize;
            let before = v["before"].as_u64();
            let after = v["after"].as_u64();
            let mut progress = None;
            let (rows, more) = if let Some(pos) = after {
                history::after_page(&chat.path, count, pos)?
            } else if let Some(pos) =
                before.filter(|_| v["include_hit"] == true && query.is_empty())
            {
                history::read_page(&chat.path, "", count, Some(pos))?
            } else if before.is_none() && v["progressive"] == true && !query.trim().is_empty() {
                let (rows, more, percent) =
                    history::search_slice(&chat.path, query, count, Duration::from_millis(350))?;
                progress = percent;
                (rows, more)
            } else {
                history::before_page(&chat.path, query, count, before)?
            };
            let needle = if v["excerpts"] == true && after.is_none() {
                history::fold(query)
            } else {
                String::new()
            };
            let mut out = vec![];
            let mut bytes = 0;
            let timings = if needle.is_empty() {
                crate::activity::summaries(&chat.path, &rows)
            } else {
                Default::default()
            };
            let mut truncated = false;
            for i in 0..rows.len() {
                let m = &rows[if after.is_some() {
                    i
                } else {
                    rows.len() - 1 - i
                }];
                let mut peer = history::peer_in(m, &chats, (chat.id != id).then_some(id));
                if let Some(p) = peer.as_mut()
                    && let Some(reference) = p["agent_ref"].as_str()
                {
                    p["agent_id"] = json!(crate::status::child_id(&chat.id, reference));
                }
                if let Some(parts) = history::excerpt(m, &needle) {
                    out.push(
                        json!({"pos":m.pos,"who":m.who,"peer":peer,"at":m.at,"excerpt":parts}),
                    );
                    continue;
                }
                let text = if peer.is_some() {
                    m.text.clone()
                } else if let Some(tool) = &m.tool {
                    if tool.kind == "peer" {
                        format!("{}\n{}", tool.title, m.text)
                    } else {
                        tool.title.clone()
                    }
                } else {
                    m.text.clone()
                };
                bytes += text.len();
                if bytes > 4 * 1024 * 1024 && !out.is_empty() {
                    truncated = true;
                    break;
                }
                let communication = peer.as_ref().map(|p| {
                    let outbound = p["out"] == true;
                    let endpoint = p["agent_ref"].as_str().or_else(|| p["thread"].as_str()).unwrap_or_default();
                    json!({"sender":if outbound {chat.id.as_str()} else {endpoint},
                        "recipient":if outbound {endpoint} else {chat.id.as_str()},
                        "direction":if outbound {"outbound"} else {"inbound"},
                        "status":if m.who == "Gửi lỗi" {"failed"} else if outbound {"unconfirmed"} else {"received"}})
                });
                out.push(json!({"pos":m.pos,"who":m.who,"routing":m.who==history::SWITCH_NOTICE,"peer":peer,"communication":communication,"at":m.at,"text":text,"blocks":m.blocks,"files":m.filenames,"images":m.images,"seconds":m.tool.as_ref().and_then(|t|timings.get(&t.call)).and_then(|v|v.seconds),"tool":m.tool.as_ref().map(|t|t.kind)}));
            }
            if after.is_none() {
                out.reverse();
            }
            Ok(
                json!({"thread":id,"messages":out,"more":progress.is_none() && (more||truncated),"progress":progress}),
            )
        }
        "state" => {
            let state = match relay::read(id, false) {
                Ok(state) => state,
                Err(error) => {
                    return Ok(json!({"thread":id,"error":error,
                    "context":history::context_meter(&Value::Null, &chat.path)}));
                }
            };
            Ok(
                json!({"thread":id,"epoch":state["epoch"],"status":state["status"]["type"],"model":state["model"],"effort":state["effort"],"goal":state["goal"],"context":history::context_meter(&state, &chat.path),"resume_turn":if state["resume"]["available"]==true && state["resume"]["epoch"]==state["epoch"] && state["status"]["type"]!="active"{state["resume"]["turn_id"].as_str()}else{None},"pending":relay::pending(id)?}),
            )
        }
        "models" => {
            let data = relay::read(id, true)?;
            Ok(json!({"thread":id,"models":data["models"]}))
        }
        "receipt" => {
            let uuid = operation(v)?;
            Ok(json!({"thread":id,"operation":uuid.to_string(),"receipt":relay::receipt(id,uuid)?}))
        }
        "goal_update" | "goal_clear" => {
            let uuid = operation(v)?;
            if let Some(receipt) = relay::receipt(id, uuid)? {
                return Ok(json!({"thread":id,"operation":uuid.to_string(),"receipt":receipt}));
            }
            let expected = json!({"thread_id":id,"epoch":v["epoch"],"goal":v["goal"]});
            if op == "goal_clear" {
                relay::goal_clear(id, &expected, v["confirmed"] == true, uuid)?;
            } else {
                relay::goal_update(id, &expected, &v["changes"], uuid)?;
            }
            Ok(json!({"thread":id,"operation":uuid.to_string(),"receipt":"accepted"}))
        }
        "send" | "stop" | "resume" | "goal" | "compact" | "configure" | "agent_send"
        | "agent_stop" => {
            let uuid = operation(v)?;
            if let Some(receipt) = relay::receipt(id, uuid)? {
                return Ok(json!({"thread":id,"operation":uuid.to_string(),"receipt":receipt}));
            }
            let action = match op {
                "agent_send" | "agent_stop" => relay::Action::Send(
                    crate::status::route(
                        id,
                        v["agent"].as_str().ok_or("Thiếu agent")?,
                        v["text"].as_str().unwrap_or_default(),
                        op == "agent_stop",
                    )?,
                    vec![],
                ),
                "send" => relay::Action::Send(
                    v["text"].as_str().unwrap_or_default().into(),
                    crate::incoming::files(id, &v["files"])?,
                ),
                "stop" => relay::Action::Stop,
                "resume" => relay::Action::Resume(
                    v["turn"].as_str().ok_or("Thiếu lượt cần tiếp tục")?.into(),
                ),
                "goal" => relay::Action::Goal(v["enabled"].as_bool().ok_or("Thiếu trạng thái")?),
                "compact" => relay::Action::Compact,
                "configure" => relay::Action::Configure(
                    v["model"].as_str().ok_or("Thiếu model")?.into(),
                    v["effort"].as_str().ok_or("Thiếu effort")?.into(),
                ),
                _ => unreachable!(),
            };
            let epoch = v["epoch"].as_str().ok_or("Cần tải lại phiên")?;
            let expected = json!({"thread_id":id,"epoch":epoch,"goal":v["goal"]});
            relay::perform_with_id(id, &expected, action, uuid)?;
            Ok(json!({"thread":id,"operation":uuid.to_string(),"receipt":"accepted"}))
        }
        _ => Err("Không hỗ trợ thao tác này".into()),
    }
}
fn operation(v: &Value) -> Res<Uuid> {
    let id = Uuid::parse_str(v["operation"].as_str().unwrap_or(""))
        .map_err(|_| "Mã thao tác không hợp lệ")?;
    if id.get_version_num() != 4 {
        return Err("Cần mã UUID v4".into());
    }
    Ok(id)
}
pub fn fixture() -> Res<()> {
    let home = std::env::var_os("COCKDEX_TEST_HOME").ok_or("Test home required")?;
    if Some(&home) != std::env::var_os("CODEX_HOME").as_ref()
        || !std::path::Path::new(&home).join("fixture-only").is_file()
    {
        return Err("Fixture required".into());
    }
    let host = start("127.0.0.1:0".parse().unwrap(), Credential::new()?)?;
    let mut args = String::new();
    use std::io::Write;
    println!("{} {}", host.addr, host.code);
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    std::io::stdin()
        .read_line(&mut args)
        .map_err(|e| e.to_string())?;
    drop(host);
    Ok(())
}
