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
fn refs(v: &Value, defs: &Value, used: &mut serde_json::Map<String, Value>) -> io::Result<()> {
    match v {
        Value::Object(o) => {
            if let Some(name) = o
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|s| s.strip_prefix("#/definitions/"))
                && !used.contains_key(name)
            {
                let item = defs.get(name).ok_or_else(fail)?;
                used.insert(name.into(), item.clone());
                refs(item, defs, used)?;
            }
            for child in o.values() {
                refs(child, defs, used)?
            }
        }
        Value::Array(a) => {
            for child in a {
                refs(child, defs, used)?
            }
        }
        _ => (),
    }
    Ok(())
}
fn schema(path: &Path) -> io::Result<Value> {
    if fs::metadata(path)?.len() > 16 * 1024 * 1024 {
        return Err(fail());
    }
    let mut v: Value = serde_json::from_slice(&fs::read(path)?)?;
    clean(&mut v);
    Ok(v)
}
fn fingerprint(dir: &Path) -> io::Result<String> {
    let mut map = serde_json::Map::new();
    for (file, methods) in [
        (
            "ClientRequest",
            "thread/resume thread/goal/set thread/goal/get thread/goal/clear thread/settings/update thread/compact/start thread/read thread/turns/list thread/items/list turn/start turn/steer turn/interrupt model/list initialize",
        ),
        (
            "ServerRequest",
            "item/tool/requestUserInput item/commandExecution/requestApproval item/fileChange/requestApproval item/permissions/requestApproval mcpServer/elicitation/request",
        ),
        (
            "ServerNotification",
            "thread/tokenUsage/updated serverRequest/resolved thread/closed thread/archived turn/completed item/started item/completed",
        ),
    ] {
        let document = schema(&dir.join(format!("{file}.json")))?;
        let rows = document["oneOf"].as_array().ok_or_else(fail)?;
        for method in methods.split_whitespace() {
            let row = rows
                .iter()
                .find(|r| r["properties"]["method"]["enum"] == json!([method]))
                .ok_or_else(fail)?;
            let mut definitions = serde_json::Map::new();
            refs(row, &document["definitions"], &mut definitions)?;
            map.insert(format!("{file}:{method}"), json!([row, definitions]));
        }
    }
    for name in "ThreadResume ThreadGoalSet ThreadGoalGet ThreadGoalClear ThreadSettingsUpdate ThreadCompactStart ThreadRead ThreadTurnsList ThreadItemsList TurnStart TurnSteer TurnInterrupt ModelList".split_whitespace(){
  map.insert(name.into(),schema(&dir.join(format!("v2/{name}Response.json")))?);
 }
    map.insert(
        "question".into(),
        schema(&dir.join("ToolRequestUserInputResponse.json"))?,
    );
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(&map)?)))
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
    if fingerprint(&schemas)? != include_str!("../protocol.sha256").trim() {
        return Err(fail());
    }
    metadata(engine)?;
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(engine)?, &mut hash)?;
    if digest != format!("{:x}", hash.finalize()) {
        return Err(fail());
    }
    Ok(())
}
#[cfg(feature = "fixture")]
pub fn inspect(dir: &Path) -> io::Result<String> {
    fingerprint(dir)
}
