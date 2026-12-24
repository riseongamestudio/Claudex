//! Explicit opt-in preparation only. Never changes environment or a user's review.
use crate::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
};

const GATES: [&str; 5] = [
    "engine_identity",
    "sandbox_service",
    "cua",
    "mcp_parent_binding",
    "desktop_metadata",
];

fn fail(message: &str) -> io::Error {
    io::Error::other(message.to_owned())
}
fn document(path: &Path) -> io::Result<Value> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > 65536 {
        return Err(fail("invalid preparation document"));
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
fn file(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || !path.is_file() {
        return Err(fail("required installed launch asset is missing"));
    }
    Ok(())
}
fn digest(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}
fn reviewed(plan: &Value, base: &Path, engine: &Path, hash: &str) -> io::Result<()> {
    if plan["schemaVersion"] != 1
        || plan["enabled"] != true
        || plan["reviewed"] != true
        || plan["registry"].as_str().map(Path::new) != Some(base.join("active.json").as_path())
        || !GATES.iter().all(|key| plan["gates"][*key] == true)
        || [
            "fixture",
            "workerEventsEnabled",
            "nativeContextRecoveryEnabled",
        ]
        .iter()
        .any(|key| plan[*key] == true)
    {
        return Err(fail(
            "existing review is disabled, unsupported or not fully reviewed; it was not changed",
        ));
    }
    let exact =
        plan["engine"].as_str().map(Path::new) == Some(engine) && plan["engineSha256"] == hash;
    if !exact && plan["autoUpdateBundledEngine"] != true {
        return Err(fail(
            "existing review does not authorize this installed engine; it was not changed",
        ));
    }
    Ok(())
}

pub fn inspect(prepare: bool) -> io::Result<Value> {
    let engine = registry::installed_desktop()?;
    file(&engine)?;
    let resources = engine
        .parent()
        .ok_or_else(|| fail("missing package resources"))?;
    let user = std::env::home_dir().ok_or_else(|| fail("missing user home"))?;
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| user.join(".codex"));
    if !home.is_absolute() || !home.is_dir() {
        return Err(fail("CODEX_HOME must be an existing absolute directory"));
    }
    let base = user.join(".cockdex/desktop-relay");
    let path = base.join("review.json");
    // Read and preserve exact original bytes, including concurrent user edits.
    let original = if path.try_exists()? {
        document(&path)?;
        Some(fs::read(&path)?)
    } else {
        None
    };
    let hash = digest(&engine)?;
    if original.is_some() {
        reviewed(&document(&path)?, &base, &engine, &hash)?;
    }

    let node = resources.join("cua_node/bin/node_repl.exe");
    let node_exe = resources.join("cua_node/bin/node.exe");
    let manifest = resources.join("cua_node/manifest.json");
    let node_manifest = document(&manifest)?;
    if node_manifest["platform"] != "windows"
        || node_manifest["node_path"] != "bin/node.exe"
        || node_manifest["node_repl_path"] != "bin/node_repl.exe"
        || node_manifest["node_modules"] != "bin/node_modules"
        || !resources.join("cua_node/bin/node_modules").is_dir()
    {
        return Err(fail("unsupported bundled CUA runtime layout"));
    }
    for asset in [
        &node,
        &node_exe,
        &resources.join("codex-code-mode-host.exe"),
        &resources.join("codex-windows-sandbox-service.exe"),
    ] {
        file(asset)?;
    }
    let plugin = resources.join("plugins/openai-bundled/plugins/unified-computer-use/.mcp.json");
    if !document(&plugin)?["mcpServers"]["cua_repl"].is_object() {
        return Err(fail("missing bundled CUA launch declaration"));
    }
    let node_hash = digest(&node)?;
    if let Some(runtime) = std::env::var_os("CODEX_MCP_NODE_PATH") {
        let runtime = PathBuf::from(runtime);
        file(&runtime)?;
        if digest(&runtime)? != digest(&node_exe)? {
            return Err(fail(
                "active MCP runtime does not match the installed package",
            ));
        }
    }
    // The actual installed cache is authoritative, rather than the disabled bundle template.
    let cache = home.join("plugins/cache/openai-bundled/unified-computer-use");
    let mut cua = Vec::new();
    for entry in fs::read_dir(cache)? {
        let candidate = entry?.path().join(".mcp.json");
        if candidate.is_file() {
            let Ok(config) = document(&candidate) else {
                continue;
            };
            let server = &config["mcpServers"]["cua_repl"];
            if server["enabled"] == true {
                let Some(command) = server["command"].as_str() else {
                    continue;
                };
                let command = PathBuf::from(command);
                if file(&command).is_err() {
                    continue;
                }
                if command
                    .file_name()
                    .is_none_or(|n| !n.eq_ignore_ascii_case("node_repl.exe"))
                    || server["args"] != json!(["--require-browser-access"])
                {
                    continue;
                }
                if !digest(&command).is_ok_and(|hash| hash == node_hash) {
                    continue;
                }
                cua.push(json!({"manifest":candidate,"command":command}));
            }
        }
    }
    if cua.is_empty() {
        return Err(fail("no enabled installed CUA launch declaration"));
    }

    let launch = validate_launch(&engine, &home, &node)?;
    crate::compat::verify(&engine, &hash)?;
    if registry::installed_desktop()? != engine || digest(&engine)? != hash {
        return Err(fail("installed Desktop changed during verification"));
    }
    if original.is_some() && fs::read(&path)? != original.as_ref().unwrap().as_slice() {
        return Err(fail("user review changed during verification"));
    }

    let mut gates = serde_json::Map::new();
    for key in GATES {
        gates.insert(key.into(), json!(true));
    }
    let evidence = json!({
        "engine_identity":"Live ChatGPT.exe path matched OS package OpenAI.Codex publisher family; exact bundled engine SHA-256 rechecked.",
        "sandbox_service":"Existing compat probe returned sandbox ready; no provisioning or user turn.",
        "cua":"Bundled runtime assets and enabled installed CUA declaration validated; live browser/UI was not exercised.",
        "mcp_parent_binding":"Windows OS package discovery; public MCP launch arguments accepted by original bundled CLI; no manufactured caller identity.",
        "desktop_metadata":"Every method, field and value the relay uses is still there; native initialize and empty isolated loaded list passed; live Desktop metadata unchanged."
    });
    let mut state = "checked";
    if prepare {
        if original.is_some() {
            state = "existing_review_verified";
        } else {
            fs::create_dir_all(&base)?;
            let plan = json!({"schemaVersion":1,"enabled":true,"reviewed":true,"engine":engine,"engineSha256":hash,
                "registry":base.join("active.json"),"gates":gates,"reviewEvidence":evidence,
                "autoUpdateBundledEngine":true,"workerEventsEnabled":false,"nativeContextRecoveryEnabled":false,
                "preserveWindowsSandboxService":true,"preserveBundledMcpLaunchContext":true});
            let mut tmp = tempfile::NamedTempFile::new_in(&base)?;
            tmp.write_all(&serde_json::to_vec_pretty(&plan)?)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&path)?;
            state = "review_created";
        }
    }
    Ok(
        json!({"state":state,"platform":"windows","plan":path,"existing_review":original.is_some(),
        "engine":engine,"engineSha256":hash,"protocolSha256":crate::compat::spoken(),
        "codex_home":home,"node_repl":node,"node_repl_sha256":node_hash,"cua_launches":cua,
        "validated_launch_args":launch.iter().map(|arg|arg.to_string_lossy()).collect::<Vec<_>>(),
        "gates":gates,"evidence":evidence,"activated":false,"environment_changed":false,"restart_required_for_activation":true,
        "live_cua_ui_verified":false}),
    )
}

pub(crate) fn validate_launch(
    engine: &Path,
    home: &Path,
    node: &Path,
) -> io::Result<Vec<std::ffi::OsString>> {
    file(node)?;
    if !home.is_absolute() || !home.is_dir() {
        return Err(fail("missing Desktop launch directory"));
    }
    let launch = vec![
        "-c".into(),
        "features.windows_sandbox_service=true".into(),
        "-c".into(),
        "features.code_mode_host=true".into(),
        "app-server".into(),
        "--analytics-default-enabled".into(),
        "--plugin-mcp-launch-cwd".into(),
        "unified-computer-use@openai-bundled".into(),
        "cua_repl".into(),
        home.as_os_str().to_owned(),
        "--mcp-launch-cwd".into(),
        "node_repl".into(),
        node.as_os_str().to_owned(),
        home.as_os_str().to_owned(),
        "--mcp-launch-cwd".into(),
        "artifact_session".into(),
        node.as_os_str().to_owned(),
        home.as_os_str().to_owned(),
    ];
    let help = tempfile::tempfile()?;
    let mut child = Command::new(engine)
        .args(&launch)
        .arg("--help")
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::from(help.try_clone()?))
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() || help.metadata()?.len() == 0 {
                return Err(fail("installed engine rejected Desktop launch arguments"));
            }
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(fail(
                "installed engine launch-argument validation timed out",
            ));
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(launch)
}
