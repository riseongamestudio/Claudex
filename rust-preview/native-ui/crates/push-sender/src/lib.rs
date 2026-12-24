//! Native, synchronous FCM HTTP v1 sender. Call on a bounded background worker.
//!
//! The caller owns notification preferences, identity, deduplication and receipts.
//! This crate never queues, persists, retries, or falls back to another project.
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use reqwest::blocking::{Client, Response};
use ring::{
    rand::SystemRandom,
    signature::{RSA_PKCS1_SHA256, RsaKeyPair},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fmt,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::{Zeroize, Zeroizing};

const PROJECT: &str = "cockdex-riseon";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const FCM_URL: &str = "https://fcm.googleapis.com/v1/projects/cockdex-riseon/messages:send";
const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const MAX_FILE: usize = 64 * 1024;
const MAX_REPLY: usize = 64 * 1024;
const MAX_DATA: usize = 3600;

/// Only `Unregistered` justifies removing this device token. Never replay an
/// `Uncertain` result: the provider may already have accepted the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    Unregistered,
    Rejected,
    Uncertain,
}
impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unregistered => "FCM device registration is no longer valid",
            Self::Rejected => "FCM message was rejected or not attempted",
            Self::Uncertain => "FCM delivery outcome is uncertain; do not replay",
        })
    }
}
impl std::error::Error for SendError {}

#[derive(Deserialize)]
struct ServiceAccount {
    #[serde(rename = "type")]
    kind: String,
    project_id: String,
    private_key_id: String,
    private_key: String,
    client_email: String,
    token_uri: String,
}
impl Drop for ServiceAccount {
    fn drop(&mut self) {
        self.private_key.zeroize();
    }
}
#[derive(Deserialize)]
struct OAuthReply {
    access_token: String,
    token_type: String,
    expires_in: u64,
}
impl Drop for OAuthReply {
    fn drop(&mut self) {
        self.access_token.zeroize();
    }
}
struct AccessToken {
    value: Zeroizing<String>,
    usable_until: Instant,
}

/// Debug never includes credentials, access tokens, device tokens or payloads.
pub struct Sender {
    client: Client,
    key: RsaKeyPair,
    key_id: String,
    email: String,
    token: Option<AccessToken>,
}
impl fmt::Debug for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender")
            .field("project", &PROJECT)
            .finish_non_exhaustive()
    }
}
impl Sender {
    /// Read only the app-private platform path. No environment credential
    /// override, legacy project, credential search, or network I/O is performed.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let expected =
            credential_path().ok_or("FCM credentials are unsupported on this platform")?;
        let parent = expected
            .parent()
            .ok_or("FCM credential location is unavailable")?
            .canonicalize()
            .map_err(|_| "FCM credential location is unavailable")?;
        let actual = path
            .canonicalize()
            .map_err(|_| "FCM credentials are unavailable")?;
        if actual.parent() != Some(parent.as_path()) || actual.file_name() != expected.file_name() {
            return Err("FCM credential path is not authorized".into());
        }
        let mut file = File::open(actual).map_err(|_| "FCM credentials are unavailable")?;
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE as u64)
        {
            return Err("FCM credential file is invalid".into());
        }
        let mut bytes = Zeroizing::new(Vec::new());
        (&mut file)
            .take((MAX_FILE + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| "FCM credentials could not be read")?;
        if bytes.len() > MAX_FILE {
            return Err("FCM credential file is too large".into());
        }
        let account = parse_account(&bytes)?;
        let key = decode_key(&account.private_key)?;
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| "FCM transport could not be initialized")?;
        Ok(Self {
            client,
            key,
            key_id: account.private_key_id.clone(),
            email: account.client_email.clone(),
            token: None,
        })
    }

    /// Perform at most one FCM POST. OAuth refresh, when needed, is a separate
    /// bounded request before that attempt. A 401 clears cache without replay.
    pub fn send(&mut self, token: &str, data: &BTreeMap<String, String>) -> Result<(), SendError> {
        self.deliver(token, data, false)
    }
    /// Normal, collapsible data-only hint. Never competes with visible alerts.
    pub fn send_widget(
        &mut self,
        token: &str,
        data: &BTreeMap<String, String>,
    ) -> Result<(), SendError> {
        self.deliver(token, data, true)
    }
    fn deliver(
        &mut self,
        token: &str,
        data: &BTreeMap<String, String>,
        widget: bool,
    ) -> Result<(), SendError> {
        // Reject expired/oversized data before making even an OAuth request.
        message(token, data, now_ms()?)?;
        self.refresh_token()?;
        // Refresh may have consumed the remaining lifetime of a queued notice.
        let mut body = message(token, data, now_ms()?)?;
        if widget {
            body["message"]["android"]["priority"] = json!("normal");
            body["message"]["android"]["collapse_key"] = json!("claudex-widget");
        }
        let access = self.token.as_ref().ok_or(SendError::Rejected)?;
        let response = self
            .client
            .post(FCM_URL)
            .bearer_auth(access.value.as_str())
            .json(&body)
            .send()
            .map_err(|_| SendError::Uncertain)?;
        let status = response.status().as_u16();
        if status == 401 {
            self.token = None;
        }
        let reply = bounded_body(response).map_err(|_| {
            if (400..500).contains(&status) && status != 408 {
                SendError::Rejected
            } else {
                SendError::Uncertain
            }
        })?;
        classify(status, &reply)
    }

    fn refresh_token(&mut self) -> Result<(), SendError> {
        if self
            .token
            .as_ref()
            .is_some_and(|t| Instant::now() < t.usable_until)
        {
            return Ok(());
        }
        self.token = None;
        let now = now_ms()? / 1000;
        let header = json!({"alg":"RS256", "typ":"JWT", "kid":self.key_id});
        let claims =
            json!({"iss":self.email, "scope":SCOPE, "aud":TOKEN_URL, "iat":now, "exp":now+3600});
        let mut assertion = Zeroizing::new(format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string()),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        ));
        let mut signature = vec![0; self.key.public().modulus_len()];
        self.key
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                assertion.as_bytes(),
                &mut signature,
            )
            .map_err(|_| SendError::Rejected)?;
        assertion.push('.');
        assertion.push_str(&URL_SAFE_NO_PAD.encode(signature));
        let started = Instant::now();
        let response = self
            .client
            .post(TOKEN_URL)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ])
            .send()
            .map_err(|_| SendError::Rejected)?;
        if response.status().as_u16() != 200 {
            return Err(SendError::Rejected);
        }
        let bytes = bounded_body(response).map_err(|_| SendError::Rejected)?;
        let reply: OAuthReply = serde_json::from_slice(&bytes).map_err(|_| SendError::Rejected)?;
        if !reply.token_type.eq_ignore_ascii_case("Bearer")
            || reply.access_token.is_empty()
            || reply.access_token.len() > 16 * 1024
            || !reply.access_token.bytes().all(|c| c.is_ascii_graphic())
            || !(61..=3600).contains(&reply.expires_in)
        {
            return Err(SendError::Rejected);
        }
        self.token = Some(AccessToken {
            value: Zeroizing::new(reply.access_token.clone()),
            usable_until: started + Duration::from_secs(reply.expires_in - 60),
        });
        Ok(())
    }
}

fn credential_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("Claudex/fcm-service-account.json"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|p| {
            PathBuf::from(p).join("Library/Application Support/Claudex/fcm-service-account.json")
        })
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}
fn parse_account(bytes: &[u8]) -> Result<ServiceAccount, String> {
    let a: ServiceAccount =
        serde_json::from_slice(bytes).map_err(|_| "FCM credentials are invalid")?;
    if a.kind != "service_account"
        || a.project_id != PROJECT
        || a.token_uri != TOKEN_URL
        || !a
            .client_email
            .ends_with("@cockdex-riseon.iam.gserviceaccount.com")
        || a.client_email.len() > 320
        || a.client_email.contains(char::is_whitespace)
        || a.private_key_id.is_empty()
        || a.private_key_id.len() > 256
        || !a
            .private_key_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("FCM credential identity is not authorized".into());
    }
    Ok(a)
}
fn decode_key(pem: &str) -> Result<RsaKeyPair, String> {
    let body = pem
        .trim()
        .strip_prefix("-----BEGIN PRIVATE KEY-----")
        .and_then(|s| s.strip_suffix("-----END PRIVATE KEY-----"))
        .ok_or("FCM signing key format is invalid")?;
    let encoded = Zeroizing::new(
        body.chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect::<String>(),
    );
    let der = Zeroizing::new(
        STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| "FCM signing key format is invalid")?,
    );
    RsaKeyPair::from_pkcs8(&der).map_err(|_| "FCM signing key is invalid".into())
}
fn now_ms() -> Result<u64, SendError> {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| SendError::Rejected)?
        .as_millis();
    u64::try_from(ms).map_err(|_| SendError::Rejected)
}
fn message(token: &str, data: &BTreeMap<String, String>, now: u64) -> Result<Value, SendError> {
    if token.is_empty()
        || token.len() > 4096
        || !token.bytes().all(|b| b.is_ascii_graphic())
        || data.is_empty()
        || data.len() > 64
        || data.keys().any(|k| {
            k.is_empty()
                || k == "from"
                || k == "message_type"
                || k.starts_with("google.")
                || k.starts_with("gcm.")
        })
        || serde_json::to_vec(data)
            .map_err(|_| SendError::Rejected)?
            .len()
            > MAX_DATA
    {
        return Err(SendError::Rejected);
    }
    let clearing = data.get("type").is_some_and(|t| t == "request_resolved");
    let ttl = if clearing {
        86400
    } else if let Some(expires) = data.get("expires_at_ms") {
        let remaining = expires
            .parse::<u64>()
            .map_err(|_| SendError::Rejected)?
            .checked_sub(now)
            .filter(|n| *n > 0)
            .ok_or(SendError::Rejected)?;
        remaining.div_ceil(1000).min(60)
    } else {
        60
    };
    Ok(json!({"message":{"token":token,"data":data,"android":{
        "priority":if clearing { "normal" } else { "high" },
        "ttl":format!("{ttl}s"), "restricted_package_name":"com.riseon.cockdex"
    }}}))
}
fn bounded_body(response: Response) -> Result<Zeroizing<Vec<u8>>, ()> {
    if response
        .content_length()
        .is_some_and(|n| n > MAX_REPLY as u64)
    {
        return Err(());
    }
    let mut bytes = Zeroizing::new(Vec::new());
    response
        .take((MAX_REPLY + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() > MAX_REPLY {
        return Err(());
    }
    Ok(bytes)
}
fn classify(status: u16, body: &[u8]) -> Result<(), SendError> {
    let parsed = serde_json::from_slice::<Value>(body).ok();
    if status == 200 {
        return if parsed
            .as_ref()
            .and_then(|v| v["name"].as_str())
            .is_some_and(|s| s.starts_with("projects/cockdex-riseon/messages/"))
        {
            Ok(())
        } else {
            Err(SendError::Uncertain)
        };
    }
    if status == 404
        && parsed
            .as_ref()
            .and_then(|v| v["error"]["details"].as_array())
            .is_some_and(|details| {
                details.iter().any(|d| {
                    d["@type"] == "type.googleapis.com/google.firebase.fcm.v1.FcmError"
                        && d["errorCode"] == "UNREGISTERED"
                })
            })
    {
        return Err(SendError::Unregistered);
    }
    Err(if (400..500).contains(&status) && status != 408 {
        SendError::Rejected
    } else {
        SendError::Uncertain
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn message_lifetimes_and_data_only() {
        let mut data = BTreeMap::from([
            ("type".into(), "task_completed".into()),
            ("expires_at_ms".into(), "2001".into()),
        ]);
        let m = message("synthetic-token", &data, 1000).unwrap();
        assert_eq!(m["message"]["android"]["ttl"], "2s");
        assert_eq!(m["message"]["android"]["priority"], "high");
        assert!(m["message"].get("notification").is_none());
        assert_eq!(
            message("synthetic-token", &data, 2001),
            Err(SendError::Rejected)
        );
        data.insert("type".into(), "request_resolved".into());
        data.insert("expires_at_ms".into(), "0".into());
        let m = message("synthetic-token", &data, 5000).unwrap();
        assert_eq!(m["message"]["android"]["ttl"], "86400s");
        assert_eq!(m["message"]["android"]["priority"], "normal");
    }
    #[test]
    fn invalid_and_utf8_oversize_payloads_are_rejected() {
        let mut data = BTreeMap::from([("body".into(), "ế".repeat(1200))]);
        assert_eq!(message("token", &data, 0), Err(SendError::Rejected));
        data = BTreeMap::from([("google.reserved".into(), "x".into())]);
        assert_eq!(message("token", &data, 0), Err(SendError::Rejected));
    }
    #[test]
    fn outcome_only_unregisters_explicit_provider_confirmation() {
        let unregistered = br#"{"error":{"details":[{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"UNREGISTERED"}]}}"#;
        assert_eq!(classify(404, unregistered), Err(SendError::Unregistered));
        assert_eq!(classify(404, b"{}"), Err(SendError::Rejected));
        assert_eq!(classify(401, unregistered), Err(SendError::Rejected));
        for status in [200, 301, 408, 500, 503] {
            assert_eq!(classify(status, b"not-json"), Err(SendError::Uncertain));
        }
        assert_eq!(
            classify(
                200,
                br#"{"name":"projects/cockdex-riseon/messages/synthetic"}"#
            ),
            Ok(())
        );
    }
    #[test]
    fn unauthorized_credentials_and_invalid_key_have_sanitized_errors() {
        let wrong = br#"{"type":"service_account","project_id":"other","token_uri":"https://oauth2.googleapis.com/token","private_key_id":"fake","private_key":"SENSITIVE_SYNTHETIC_MARKER","client_email":"fake@other.iam.gserviceaccount.com"}"#;
        let err = parse_account(wrong).err().unwrap();
        assert!(!err.contains("SENSITIVE_SYNTHETIC_MARKER"));
        assert!(decode_key("not-a-key").is_err());
    }
}
