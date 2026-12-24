# Native FCM transport

`claudex-push-sender` is a synchronous library for a desktop background worker.
Use `Sender::from_file(&path)` and `sender.send(&token, &data)`; construct one sender
per worker so OAuth access tokens can be cached in RAM. The only permitted project
is `cockdex-riseon`, with the fixed Google OAuth and FCM HTTPS endpoints. No
credentials are embedded. File input is limited to 64 KiB at:

- Windows: `%LOCALAPPDATA%/Claudex/fcm-service-account.json`
- macOS: `~/Library/Application Support/Claudex/fcm-service-account.json`

The caller owns consent/preferences, public-only content, event identities,
deduplication, cancellation and queue age. Data-only requests preserve the legacy
Android package restriction, high priority and at most 60 seconds TTL; a provided
`expires_at_ms` shortens that TTL and expired notices are rejected before send.
`request_resolved` tombstones use normal priority and 24 hours TTL, preserving
their `expires_at_ms=0` payload for older-client compatibility. Serialized data is
limited to 3600 bytes, including Unicode, leaving FCM envelope overhead.

There is at most one OAuth request if needed, then one FCM POST per call; redirects,
reqwest retries and proxy inheritance are disabled. Each request has a 3-second
connect / 8-second total timeout. Neither a 401 nor a transient error causes a
replay. `Unregistered` requires an explicit 404 FCM `UNREGISTERED` detail;
`Rejected` means local/auth rejection or an explicit 4xx rejection; `Uncertain`
means the provider may already have accepted the request. Do not replay uncertain
messages or remove tokens for generic failures. No provider error/body, device
token, private key or access token is included in returned errors or Debug.

Offline checks: `cargo fmt --check`, `cargo test --offline`, and
`cargo clippy --offline --all-targets -- -D warnings`. Unit tests never load live
credentials or use the network. They cover outcome classification, bounded data
and TTL, cancellation compatibility, and sanitized credential errors. A live
provider acceptance/delivery gate remains unverified until separately authorized.

References: [FCM HTTP v1 authorization](https://firebase.google.com/docs/cloud-messaging/send/v1-api),
[FCM error codes](https://firebase.google.com/docs/reference/fcm/rest/v1/ErrorCode),
[ring RSA signing](https://docs.rs/ring/0.17.14/ring/rsa/struct.KeyPair.html).
