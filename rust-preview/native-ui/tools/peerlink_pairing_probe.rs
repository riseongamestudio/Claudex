//! Ephemeral community-discovery smoke. Never loads a user's pairing key.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::json;
use std::time::Instant;

fn main() {
    if std::env::args().any(|a| a == "--live-read-only") {
        let path = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap())
            .join("Claudex/RustPreview/pairing.json");
        let intent: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(intent["enabled"] == true && intent["remote"] == true && intent["has_key"] == true);
        let key = keyring::Entry::new(
            "Cockdex.RustPreview.Pairing",
            intent["generation"].as_str().unwrap(),
        )
        .unwrap()
        .get_password()
        .unwrap();
        let pair = peerlink::PairKey::new("com.riseon.cockdex", &key).unwrap();
        let now = Instant::now();
        let result = peerlink::request_observed(&pair, &json!({"action":"list"}));
        println!(
            "{}",
            match result {
                Ok((reply, route)) =>
                    json!({"status":"PASS","elapsed_ms":now.elapsed().as_millis(),"route":format!("{route:?}"),"chat_count":reply["chats"].as_array().map(Vec::len),"error":reply["error"]}),
                Err(e) => json!({"status":"FAIL","elapsed_ms":now.elapsed().as_millis(),"error":e}),
            }
        );
        return;
    }
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).unwrap();
    let key = peerlink::PairKey::new(
        "com.riseon.cockdex-pairing-probe",
        &URL_SAFE_NO_PAD.encode(secret),
    )
    .unwrap();
    let now = Instant::now();
    let host = peerlink::RemoteHost::start(&key, |v| json!({"echo": v})).unwrap();
    eprintln!("host_bound_ms={}", now.elapsed().as_millis());
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut result = peerlink::request_observed(&key, &json!({"action":"list","nonce":1}));
        for attempt in 1..4 {
            if result.is_ok() {
                break;
            }
            eprintln!("read_only_attempt_{attempt}={result:?}");
            std::thread::sleep(std::time::Duration::from_secs(2));
            result = peerlink::request_observed(&key, &json!({"action":"list","nonce":1}));
        }
        let _ = tx.send(
            result.map(|(reply, route)| json!({"reply":reply,"route": format!("{route:?}")})),
        );
    });
    let result = rx.recv_timeout(std::time::Duration::from_secs(40));
    println!(
        "{}",
        json!({"elapsed_ms":now.elapsed().as_millis(),"result":format!("{result:?}")})
    );
    host.close().unwrap();
    std::process::exit(if matches!(result, Ok(Ok(_))) { 0 } else { 1 });
}
