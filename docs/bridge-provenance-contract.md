# Bridge author projection v1

This optional display-only integration does not change native Codex sender chips,
message text, caller IDs, routing, permissions or model authority. It separates a
verified bridge sender from the Codex chat used to transport the message.

The packaged bridge may publish its own verified delivery metadata, bound to one
exact authoritative native incoming item. Claudex reads this public projection;
it does not read the bridge's private delivery ledger or borrow a chat context.
The trust boundary is the current OS account, as for other local app state. This
is not cryptographic process attestation against malicious same-user software.

## Record

Default root: `~/.cockdex/bridge-provenance/v1/`. No app-specific user setup or
AGENTS file is required. Relative path:
`<recipient-thread-UUID>/<sha256(native-message-ID)>/<sha256(bridge-message-ID)>.json`.
Records are atomic, immutable and at most4096 UTF-8 bytes. Do not follow symlinks.

Exact allowed JSON fields:

```json
{
  "schema_version": 1,
  "issuer": "bridge-claude-codex",
  "issuer_version": "1.2.3+cockdex.20261212",
  "evidence": "verified-delivery-and-native-item",
  "bridge_message_id": "actual-bridge-message-ID",
  "recipient_thread_id": "actual-recipient-UUID",
  "native_message_id": "actual-fco-ID",
  "transport_thread_id": "actual-native-source-thread-UUID",
  "native_text_sha256": "sha256-of-existing-decoded-and-trimmed-native-input-text",
  "message_sha256": "sha256-of-the-exact-original-bridge-message",
  "sender_app": "claude",
  "sender_id": "actual-verified-source-conversation-UUID",
  "created_at": 1797090000000
}
```

Only `claude` and `codex` sender apps are allowed. Message IDs are bounded ASCII
letters/digits/underscore/hyphen,1–256 characters; UUIDs are lowercase canonical.
Both digests are lowercase64-character hex. Date is an integer epoch millisecond
value. No message body, credential, path, native access descriptor or capability
is exported. Display source labels come from app constants or independently read
Codex titles, never from arbitrary record labels.
`native_text_sha256` uses the existing native extractor canonicalization:
HTML-unescape the `<input>` content, then trim its outside whitespace. This does
not change displayed text normalization. `message_sha256` preserves the exact
original bridge message, including any edge whitespace.

## Publisher binding

Before an already-authorized bridge send, observe the verified exact recipient's
native rollout identity and byte offset read-only. After one successful send,
inspect only a bounded appended tail, accepting only exact native
`codex_app.send_message_to_thread` incoming records. Require one distinct new
native item ID, exact recipient, unchanged payload text and observed transport
thread. Mirrored records of the same native ID count once; two distinct matching
IDs are ambiguous and produce no record. Validate the original session header
and path under the configured Codex session/archive roots. Truncation, rotation,
missing/ambiguous source, timeout or delivery uncertainty produces no author
claim. Never retry native delivery to obtain provenance. Failed projection must
not change successful delivery into an error or cause a resend.

For historical migration only, the main chat can use the supported `list_received`
tool to verify exact recipient/from/bridgeID/body. It can then bind a uniquely
matching authoritative native item, preserving both exact text hashes. A quoted
header alone does not authorize attribution. Migration is separate from the
automatic future-send publisher and does not claim that the new plugin ran then.

## Reader and UI

Require every binding above to match the actual parsed item. Conflicting claims
for one native item fail closed; unknown versions, malformed JSON, duplicates,
oversized files and unsafe paths are ignored. A verified author is display-only.
Carrier metadata remains separate. Missing provenance retains honest transport
labelling; it never invents Claude or treats AI content as a human request.
The original content and identity remain available for audits. A verified legacy
wrapper may be hidden only if its remaining exact body hashes to message_sha256;
otherwise retain the full original text. No historical user message is rewritten.
