//! The session list is asked for every few seconds and rarely differs. A phone
//! says which list it holds and is sent only the rows that changed since.
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

fn hash(value: impl Hash) -> u64 {
    let mut state = std::hash::DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}
fn id(row: &Value) -> &str {
    row["id"].as_str().unwrap_or_default()
}

/// What a row says, whenever it is said.
fn mark(row: &Value) -> u64 {
    let mut kept = row.clone();
    // "3 minutes ago" is only the time said again.
    if let Some(fields) = kept.as_object_mut() {
        fields.remove("updated");
    }
    hash(kept.to_string())
}
/// A phone started anew holds rows of a list this computer no longer knows. It
/// tells what each of them says, and is sent only what says otherwise.
fn told(text: &str) -> Option<HashSet<u64>> {
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(text)
        .ok()?;
    (raw.len() % 8 == 0 && raw.len() <= 8 * 20_000).then(|| {
        raw.chunks_exact(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
            .collect()
    })
}

/// The computer's side: lists sent lately, as a mark for each row.
#[derive(Default)]
pub struct Sent(VecDeque<(String, HashMap<String, u64>)>);
impl Sent {
    pub fn reply(&mut self, chats: Vec<Value>, have: Option<&str>, holds: Option<&str>) -> Value {
        let marks: HashMap<String, u64> = chats
            .iter()
            .map(|row| (id(row).to_owned(), mark(row)))
            .collect();
        let mut order: Vec<_> = marks.iter().collect();
        order.sort();
        let list = format!("{:016x}", hash(order));
        let base =
            have.and_then(|have| Some(self.0.iter().find(|(name, _)| name == have)?.1.clone()));
        if !self.0.iter().any(|(name, _)| *name == list) {
            self.0.push_back((list.clone(), marks.clone()));
            if self.0.len() > 6 {
                self.0.pop_front();
            }
        }
        let Some(base) = base else {
            if let Some(held) = holds.and_then(told) {
                let now: HashSet<u64> = marks.values().copied().collect();
                let changed: Vec<_> = chats
                    .iter()
                    .filter(|row| marks.get(id(row)).is_none_or(|mark| !held.contains(mark)))
                    .collect();
                let dropped: Vec<_> = held.difference(&now).collect();
                return json!({"list":list,"changed":changed,"dropped":dropped});
            }
            return json!({"list":list,"chats":chats});
        };
        let gone: Vec<_> = base.keys().filter(|id| !marks.contains_key(*id)).collect();
        let changed: Vec<_> = chats
            .iter()
            .filter(|row| base.get(id(row)) != marks.get(id(row)))
            .collect();
        json!({"list":list,"base":have,"changed":changed,"gone":gone})
    }
}
pub fn reply(chats: Vec<Value>, request: &Value) -> Value {
    static SENT: Mutex<Sent> = Mutex::new(Sent(VecDeque::new()));
    let mut sent = SENT.lock().unwrap_or_else(|e| e.into_inner());
    sent.reply(chats, request["have"].as_str(), request["marks"].as_str())
}

/// The phone's side: the whole list as last put together, for one computer.
#[derive(Default)]
pub struct Held {
    code: String,
    list: String,
    chats: Vec<Value>,
    /// By the clock on the wall: a phone asleep does not count its seconds.
    at: Option<std::time::SystemTime>,
}
impl Held {
    /// The rows kept from an earlier run.
    pub fn kept(code: &str, chats: Vec<Value>) -> Self {
        Self {
            code: code.to_owned(),
            list: String::new(),
            chats,
            at: None,
        }
    }
    pub fn request(&self, code: &str) -> Value {
        let mut request = json!({"action":"list"});
        if self.code != code {
            return request;
        }
        if !self.list.is_empty() {
            request["have"] = json!(self.list);
        }
        // The computer keeps the last few lists only.
        let recent = self
            .at
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age.as_secs() < 60);
        if !self.chats.is_empty() && (self.list.is_empty() || !recent) {
            use base64::Engine;
            let marks: Vec<u8> = self
                .chats
                .iter()
                .flat_map(|row| mark(row).to_le_bytes())
                .collect();
            request["marks"] = json!(base64::engine::general_purpose::STANDARD.encode(marks));
        }
        request
    }
    /// The whole list again, and whether it differs from the one before.
    pub fn take(&mut self, code: &str, mut reply: Value) -> Result<(Value, bool), String> {
        let list = reply["list"].as_str().unwrap_or_default().to_owned();
        if let Some(chats) = reply["chats"].as_array_mut() {
            *self = Self {
                code: code.to_owned(),
                list,
                chats: std::mem::take(chats),
                at: Some(std::time::SystemTime::now()),
            };
            return Ok((json!({"chats":self.chats}), true));
        }
        let Some(changed) = reply["changed"].as_array_mut().map(std::mem::take) else {
            return Err(reply["error"]
                .as_str()
                .unwrap_or("Danh sách không hợp lệ")
                .to_owned());
        };
        let mut differs = false;
        if self.code == code
            && let Some(dropped) = reply["dropped"].as_array()
        {
            let dropped: HashSet<u64> = dropped.iter().filter_map(Value::as_u64).collect();
            differs = !dropped.is_empty();
            self.chats.retain(|row| !dropped.contains(&mark(row)));
        } else if self.code != code || reply["base"].as_str() != Some(&self.list) {
            *self = Self::default();
            return Err("Danh sách vừa đổi, đang đọc lại".into());
        }
        let gone = reply["gone"].as_array().into_iter().flatten();
        let old: HashSet<String> = gone
            .filter_map(Value::as_str)
            .chain(changed.iter().map(id))
            .map(str::to_owned)
            .collect();
        differs |= !old.is_empty();
        self.chats.retain(|row| !old.contains(id(row)));
        self.chats.extend(changed);
        self.list = list;
        self.at = Some(std::time::SystemTime::now());
        Ok((json!({"chats":self.chats}), differs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: &str, title: &str, ago: &str) -> Value {
        json!({"id":id,"name":title,"updated":ago})
    }
    fn names(reply: &Value) -> Vec<String> {
        let rows = reply["chats"].as_array().unwrap().iter();
        let mut names: Vec<_> = rows
            .map(|r| r["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn only_what_changed_travels_and_the_whole_list_comes_out() {
        let (mut sent, mut held) = (Sent::default(), Held::default());
        let mut ask = |held: &mut Held, rows: Vec<Value>| {
            let request = held.request("k");
            let reply = sent.reply(rows, request["have"].as_str(), request["marks"].as_str());
            let size = reply["changed"].as_array().map(Vec::len);
            let (list, differs) = held.take("k", reply).unwrap();
            (names(&list), size, differs)
        };
        let first = vec![
            row("a", "A", "1 phút trước"),
            row("b", "B", "x"),
            row("c", "C", "x"),
        ];
        assert_eq!(
            ask(&mut held, first),
            (vec!["A".into(), "B".into(), "C".into()], None, true)
        );
        let later = vec![
            row("a", "A", "2 phút trước"),
            row("b", "B", "x"),
            row("c", "C", "x"),
        ];
        assert_eq!(ask(&mut held, later).1, Some(0));
        let edited = vec![row("a", "A2", "x"), row("d", "D", "x"), row("c", "C", "x")];
        assert_eq!(
            ask(&mut held, edited),
            (vec!["A2".into(), "C".into(), "D".into()], Some(2), true)
        );
        // Another computer, or one that restarted, knows nothing of this list.
        assert_eq!(held.request("other").get("have"), None);
        let reply = Sent::default().reply(
            vec![row("a", "A", "x")],
            held.request("k")["have"].as_str(),
            None,
        );
        assert_eq!(names(&held.take("k", reply).unwrap().0), ["A"]);
    }

    #[test]
    fn a_phone_started_anew_is_sent_only_what_its_kept_rows_do_not_say() {
        let kept = vec![
            row("a", "A", "1 phút trước"),
            row("b", "B", "x"),
            row("c", "C", "x"),
        ];
        let now = vec![
            row("a", "A", "9 giờ trước"),
            row("b", "B2", "x"),
            row("d", "D", "x"),
        ];
        let mut held = Held::kept("k", kept.clone());
        let request = held.request("k");
        assert!(request["marks"].is_string() && request.get("have").is_none());
        assert_eq!(held.request("other").get("marks"), None);
        let ask = |sent: &mut Sent, request: &Value, rows: &[Value]| {
            sent.reply(
                rows.to_vec(),
                request["have"].as_str(),
                request["marks"].as_str(),
            )
        };
        let mut sent = Sent::default();
        let reply = ask(&mut sent, &request, &now);
        assert_eq!(reply["changed"].as_array().unwrap().len(), 2);
        let (list, differs) = held.take("k", reply).unwrap();
        assert_eq!(names(&list), ["A", "B2", "D"]);
        assert!(differs);
        // From here on the list has a name both know.
        let request = held.request("k");
        assert!(request["have"].is_string() && request.get("marks").is_none());
        let reply = ask(&mut sent, &request, &now);
        assert_eq!(reply["changed"].as_array().unwrap().len(), 0);
        assert!(!held.take("k", reply).unwrap().1);
        // Nothing new, and what cannot be read is answered with everything.
        let mut same = Held::kept("k", now.clone());
        let reply = ask(&mut sent, &same.request("k"), &now);
        assert!(!same.take("k", reply).unwrap().1);
        let reply = sent.reply(now, None, Some("?"));
        assert_eq!(reply["chats"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn a_change_to_a_list_no_longer_held_is_not_mixed_in() {
        let mut held = Held::default();
        assert!(
            held.take("k", json!({"base":"x","list":"y","changed":[],"gone":[]}))
                .is_err()
        );
        assert_eq!(held.take("k", json!({"error":"hỏng"})).unwrap_err(), "hỏng");
        // An older computer sends everything and gives the list no name.
        held.take("k", json!({"chats":[row("a", "A", "x")]}))
            .unwrap();
        assert_eq!(held.request("k").get("have"), None);
    }
}
