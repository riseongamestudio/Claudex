//! Model-free checks for automatic Windows package changes. Never runs a user turn.
use super::*;
use sha2::{Digest, Sha256};
use std::os::windows::process::CommandExt;
use std::{fs, path::Path, time::Instant};

fn fail() -> io::Error {
    io::Error::other("unverified Desktop protocol")
}
fn clean(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for key in ["description", "title", "examples", "$schema"] {
                if o.get(key).is_some_and(|v| v.is_string() || v.is_array()) {
                    o.remove(key);
                }
            }
            for child in o.values_mut() {
                clean(child)
            }
        }
        Value::Array(a) => {
            for child in a {
                clean(child)
            }
        }
        _ => (),
    }
}
fn schema(path: &Path) -> io::Result<Value> {
    if fs::metadata(path)?.len() > 16 * 1024 * 1024 {
        return Err(fail());
    }
    let mut v: Value = serde_json::from_slice(&fs::read(path)?)?;
    clean(&mut v);
    Ok(v)
}
/// What this relay speaks, taken from the build it was reviewed against.
const SPOKEN: &str = include_str!("../protocol.json");
/// Names what a stored result was checked against.
pub fn spoken() -> String {
    format!("{:x}", Sha256::digest(SPOKEN))
}
/// Whether the other side says it or is told it.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Told,
    Says,
}
/// Codex grows with nearly every update. A build may add what nobody has to
/// send or read; it may not drop, rename or retype anything spoken here, nor
/// ask for more than is sent.
fn speaks(old: &Value, new: &Value, way: Way) -> bool {
    let subset = |a: &Value, b: &Value| match (a.as_array(), b.as_array()) {
        (Some(a), Some(b)) => a.iter().all(|x| b.contains(x)),
        (None, _) => true,
        (Some(a), None) => a.is_empty(),
    };
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            let (must, may) = (old.get("required"), new.get("required"));
            let (must, may) = (must.unwrap_or(&Value::Null), may.unwrap_or(&Value::Null));
            let asked = match way {
                Way::Told => subset(may, must),
                Way::Says => subset(must, may),
            };
            // A new word here is a new rule, not a new field.
            let ruled = b.keys().all(|k| k == "required" || a.contains_key(k));
            asked
                && ruled
                && a.iter().all(|(key, a)| match (key.as_str(), b.get(key)) {
                    ("required", _) => true,
                    (_, None) => false,
                    ("properties" | "definitions" | "rows", Some(b)) => named(a, b, way),
                    ("enum", Some(b)) => subset(a, b),
                    ("oneOf" | "anyOf", Some(b)) => match (a.as_array(), b.as_array()) {
                        (Some(a), Some(b)) => a.iter().all(|a| b.iter().any(|b| speaks(a, b, way))),
                        _ => false,
                    },
                    (_, Some(b)) => speaks(a, b, way),
                })
        }
        _ => old == new,
    }
}
fn named(old: &Value, new: &Value, way: Way) -> bool {
    match (old.as_object(), new.as_object()) {
        (Some(a), Some(b)) => a
            .iter()
            .all(|(key, a)| b.get(key).is_some_and(|b| speaks(a, b, way))),
        _ => false,
    }
}
fn understood(dir: &Path) -> io::Result<()> {
    let spoken: Value = serde_json::from_str(SPOKEN)?;
    for (file, old) in spoken.as_object().ok_or_else(fail)? {
        let (new, way) = match file.as_str() {
            "ClientRequest" | "ServerRequest" | "ServerNotification" => {
                let mut document = schema(&dir.join(format!("{file}.json")))?;
                let all = document["oneOf"].as_array().ok_or_else(fail)?;
                let mut rows = serde_json::Map::new();
                for method in old["rows"].as_object().ok_or_else(fail)?.keys() {
                    let row = all
                        .iter()
                        .find(|r| r["properties"]["method"]["enum"] == json!([method]))
                        .ok_or_else(fail)?;
                    rows.insert(method.clone(), row.clone());
                }
                let way = if file == "ClientRequest" {
                    Way::Told
                } else {
                    Way::Says
                };
                let definitions = document["definitions"].take();
                (json!({"rows":rows,"definitions":definitions}), way)
            }
            "question" => (
                schema(&dir.join("ToolRequestUserInputResponse.json"))?,
                Way::Told,
            ),
            name => (
                schema(&dir.join(format!("v2/{name}Response.json")))?,
                Way::Says,
            ),
        };
        if !speaks(old, &new, way) {
            return Err(fail());
        }
    }
    Ok(())
}
fn command(engine: &Path) -> Command {
    let mut c = Command::new(engine);
    c.creation_flags(0x08000000)
        .env_remove("CODEX_WINDOWS_REGISTERED_CORE")
        .env_remove("CODEX_WINDOWS_SANDBOX_PACKAGE_FAMILY")
        .stderr(Stdio::null());
    c
}
fn finish(child: &mut std::process::Child, deadline: Instant) -> io::Result<()> {
    while Instant::now() < deadline {
        if let Some(s) = child.try_wait()? {
            return if s.success() { Ok(()) } else { Err(fail()) };
        }
        thread::sleep(Duration::from_millis(25))
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(fail())
}
fn metadata(engine: &Path) -> io::Result<()> {
    let mut child = command(engine)
        // Sandbox enrollment belongs to the actual Desktop profile. An empty
        // temporary CODEX_HOME always reports notConfigured on a clean launch.
        // The probe only reads readiness and the list of loaded threads.
        .args(["-c", "features.windows_sandbox_service=true", "app-server"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut stream = io::BufReader::new(output);
        let check = (|| -> io::Result<()> {
            for (id, request) in [
                (
                    1,
                    json!({"method":"initialize","id":1,"params":{"clientInfo":{"name":"cockdex-compat","version":"1"},"capabilities":{"experimentalApi":true}}}),
                ),
                (0, json!({"method":"initialized"})),
                (2, json!({"method":"thread/loaded/list","id":2,"params":{}})),
                (3, json!({"method":"windowsSandbox/readiness","id":3})),
            ] {
                writeln!(input, "{request}")?;
                input.flush()?;
                if id == 0 {
                    continue;
                }
                loop {
                    let mut line = Vec::new();
                    stream.by_ref().take(4194305).read_until(b'\n', &mut line)?;
                    if line.is_empty() || line.len() > 4194304 {
                        return Err(fail());
                    }
                    let v: Value = serde_json::from_slice(&line)?;
                    if v["id"] != id {
                        continue;
                    }
                    if v.get("error").is_some()
                        || match id {
                            1 => !v["result"]["userAgent"].is_string(),
                            2 => v["result"]["data"] != json!([]),
                            _ => v["result"]["status"] != "ready",
                        }
                    {
                        return Err(fail());
                    }
                    break;
                }
            }
            Ok(())
        })();
        drop(input);
        let _ = tx.send(check);
        let _ = io::copy(&mut stream, &mut io::sink());
    });
    if !matches!(rx.recv_timeout(Duration::from_secs(8)), Ok(Ok(()))) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(fail());
    }
    finish(&mut child, Instant::now() + Duration::from_secs(3))
}
pub fn verify(engine: &Path, digest: &str) -> io::Result<()> {
    let tmp = tempfile::Builder::new()
        .prefix("cockdex-compat-")
        .tempdir()?;
    let schemas = tmp.path().join("schemas");
    let home = tmp.path().join("home");
    fs::create_dir(&home)?;
    let mut child = command(engine)
        .env("CODEX_HOME", &home)
        .args([
            "app-server",
            "generate-json-schema",
            "--experimental",
            "--out",
        ])
        .arg(&schemas)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    finish(&mut child, Instant::now() + Duration::from_secs(12))?;
    understood(&schemas)?;
    metadata(engine)?;
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(engine)?, &mut hash)?;
    if digest != format!("{:x}", hash.finalize()) {
        return Err(fail());
    }
    Ok(())
}
#[cfg(feature = "fixture")]
pub fn inspect(dir: &Path) -> io::Result<()> {
    understood(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_may_add_but_not_take_away() {
        let field = |kind: &str| json!({"type":kind});
        let old = json!({"type":"object","required":["id"],
            "properties":{"id":field("string"),"kind":{"enum":["a"]}},
            "oneOf":[{"$ref":"#/definitions/A"}],"definitions":{"A":field("string")}});
        let both = |new: &Value| (speaks(&old, new, Way::Told), speaks(&old, new, Way::Says));
        let with = |change: &dyn Fn(&mut Value)| {
            let mut new = old.clone();
            change(&mut new);
            both(&new)
        };
        assert_eq!(both(&old), (true, true));
        // Something more: a field, a value, a shape.
        assert_eq!(
            with(&|v| v["properties"]["more"] = field("string")),
            (true, true)
        );
        assert_eq!(
            with(&|v| v["properties"]["kind"]["enum"] = json!(["b", "a"])),
            (true, true)
        );
        assert_eq!(
            with(&|v| {
                v["definitions"]["B"] = field("null");
                v["oneOf"] = json!([{"$ref":"#/definitions/B"},{"$ref":"#/definitions/A"}]);
            }),
            (true, true)
        );
        // Asked for what is not sent, or no longer promised.
        assert_eq!(
            with(&|v| v["required"] = json!(["id", "more"])),
            (false, true)
        );
        assert_eq!(with(&|v| v["required"] = json!([])), (true, false));
        // Gone, retyped, narrowed.
        assert_eq!(with(&|v| v["properties"] = json!({})), (false, false));
        assert_eq!(
            with(&|v| v["properties"]["id"] = field("integer")),
            (false, false)
        );
        assert_eq!(
            with(&|v| v["definitions"]["A"] = field("integer")),
            (false, false)
        );
        assert_eq!(
            with(&|v| v["additionalProperties"] = json!(false)),
            (false, false)
        );
    }
}
