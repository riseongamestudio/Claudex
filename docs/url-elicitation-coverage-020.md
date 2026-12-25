# URL elicitation: legitimate remote route and boundaries

Assessment, 2026-12-12. The research phase was read-only. The authorized source
implementation phase below followed it; no actual auth URL was opened or auth
response dispatched, and no running helper/plan/configuration changed.

## Decision

A generic MCP URL elicitation is not inherently Desktop-only. A user can consent
on Claudex and use their phone's browser if the provider supports that user's
cross-device flow. The blanket `mode == 'url'` exclusion and its “never claim
remote identity” comment are current implementation choices, not a protocol
requirement to perform every URL flow on the PC.

This does not prove that every provider URL works on a phone. A PC-loopback
callback, device-bound browser session, OS credential requirement or an explicit
attestation/user-verification mechanism may require its original environment.
Such requirements must be established for that request, not inferred from
`mode: url` alone. Claudex must not rewrite an OAuth URL, substitute a callback,
export cookies or fabricate device/attestation data to make one work.

## Official semantics

MCP 2025-11-25 defines URL `accept` as consent, not completed authorization.
The client shows server attribution, full URL and host before explicit consent;
it must neither prefetch nor inspect the external page or user inputs. The
server verifies the user and retains third-party credentials. Completion is
optional: `notifications/elicitation/complete` names the original opaque
`elicitationId`, goes only to the initiating client, and unknown/already-complete
IDs are ignored. Missing completion needs retry/cancel controls rather than a
false success. [Official elicitation specification](https://modelcontextprotocol.io/specification/2025-11-25/client/elicitation)

Official security guidance calls for production HTTPS and non-shell platform
URL APIs. Dangerous schemes include `javascript:`, `data:` and `file:`. OAuth state,
redirect validation and identity binding remain server responsibilities.
[Official security guidance](https://modelcontextprotocol.io/specification/2025-11-25/basic/security_best_practices#oauth-authorization-url-validation)

The authorized generic Claudex opener accepts reviewed HTTP and HTTPS URLs,
including LAN development links; it does not rewrite the server's URL or add an
unrequested loopback-only product gate. The UI must show the actual scheme.

## Exact native engine surface

The pinned generated engine schema is
`work/approval-schema-audit-2770/McpServerElicitationRequestParams.json`:

```json
{
  "id": "exact-native-json-rpc-request-id",
  "method": "mcpServer/elicitation/request",
  "params": {
    "threadId": "original-thread-id",
    "serverName": "original-server-name",
    "turnId": null,
    "mode": "url",
    "message": "provider explanation",
    "url": "https://provider.example/connect?...",
    "elicitationId": "opaque-server-elicitation-id"
  }
}
```

`turnId` may be omitted/null. `environmentId` is optional/nullable registration
scope, not necessarily the execution environment. `_meta` is arbitrary optional
metadata. These are original native fields; no caller identity should be
invented. The external response remains tied to the current helper epoch,
native request ID, thread and request instance, exactly as other relay replies.

For URL mode, the intended result is exactly one of:

```json
{"action":"accept"}
{"action":"decline"}
{"action":"cancel"}
```

There is no form `content` or persistence `_meta` to send on URL acceptance.
The native response schema requires `action`; its optional content annotation
concerns structured form input. App-server documentation describes the request
shapes and subsequent `serverRequest/resolved` lifecycle event.
[Official App Server documentation](https://developers.openai.com/codex/app-server#mcp-server-elicitation-requests)

The native generated `ServerRequest.ts` separately lists
`attestation/generate`; `InitializeCapabilities.ts` separately opts into that
mechanism with `requestAttestation`, and `AttestationGenerateResponse.ts`
contains an opaque token. A URL-accept response neither generates nor replaces
that token. Existing checks for actual attestation, verification or challenge
requests should remain separate gates.

## Response resolution is not provider completion

`serverRequest/resolved` can retire the exact answered prompt. It must not mark
the external OAuth/payment interaction as successfully completed. Likewise,
returning to Claudex, browser-launch success and a human “I finished” message
cannot prove provider completion.

The engine's pinned `ServerNotification` schema has no dedicated
`notifications/elicitation/complete` variant. It does include
`mcpServer/event/stream/notification` with `subscriptionId` and a generic
`notification: {method, params}`. That envelope could carry raw events, but its
mere presence is not evidence that this Desktop owner's flow exposes a given
completion notification. No such delivery was exercised here. Do not synthesize
one or treat `mcpServer/oauthLogin/completed` as a generic third-party
elicitation completion; that is a different operation.

For a future implementation, keep two correlated states:

| State | Evidence | UI meaning |
| --- | --- | --- |
| Consent decision pending | Original request is pending | User may open/accept, decline or cancel |
| Consent submitted/resolved | Exact reply and native resolution | Original prompt answered; external flow may still be running |
| External completion observed | Verified original server event with matching server/session/elicitation identity | Provider flow reported complete |
| Completion unknown | No supported completion event | Show unconfirmed state with manual continuation; never claim success |

The `-32042` URL-elicitation-required error is a further MCP retry path, not an
instruction to replay arbitrary user/model work. The Claudex client should not
retry an original operation automatically unless the owner exposes an exact,
supported retry operation and its delivery/idempotency are known.

## Implementation design

The following design also records requirements that need integration/runtime
validation before claiming the complete feature:

1. Add a new helper capability `supports_url_elicitation`. Mirror validated
   generic URL requests without changing their native identity. Validate
   URL-mode results as the exact action-only objects above. Continue excluding
   distinct attestation/verification mechanisms. Do not change native initialize
   declarations, signed browser identity or security policy to force delivery.
2. Show requesting server, original message and complete literal URL with a
   prominent parsed host. Render the URL as text until the person explicitly
   chooses the external-opening action. No preview image, favicon fetch, link
   expansion, redirect probe or backend fetch of that URL.
3. Add a narrowly typed external-opening adapter used only by this UI. Bind its
   payload to the original pending request instance and exact displayed URL;
   reject a changed/stale URL, unsafe scheme, embedded credentials and missing
   user activation. Return dispatch success/failure, not authentication success.
   User consent and the exact action response must not be silently inferred from
   a visibility/resume event.
4. **Android:** the existing `route()` is not sufficient: same-origin URLs stay
   inside Claudex. A dedicated gesture-only native route must force the approved
   URL into an external browser with `ACTION_VIEW`/`CATEGORY_BROWSABLE`, even for
   same-origin content. Validate the currently displayed Claudex origin and
   captured navigation generation before returning any result. Prefer a narrow
   route over exposing arbitrary JavaScript-to-native launch commands. The
   existing exported `cockdex://connect` setup route must not become an
   unrestricted external-open/auth callback endpoint.
5. **Windows:** `NativeFolderPicker` currently exposes folder/clipboard methods,
   not a URL-elicitation contract. A direct in-window anchor may navigate the
   privileged app renderer. Use a narrow native external-browser path, with
   trusted Claudex origin and actual user-initiated navigation enforced. Check
   WebView2's user-initiation signal where available. Do not use a command string
   or rely solely on JavaScript claiming that a user clicked. No auth page may
   replace the privileged Claudex renderer or share its native JS bridge.
6. Keep the consent lifecycle visible after launch. If dispatch fails, report
   failure/cancel rather than successful opening. If reply delivery is uncertain,
   retain an uncertain state and inspect the original request; do not auto-send
   another response. Do not block on or claim an unobservable provider outcome.
7. Old 019 cannot accept this route and has no capability flag. On it, show the
   request and a truthful unavailable-control explanation; do not send a chat
   message, spoof acceptance or attempt direct reply injection. New helper
   activation remains a separate normal Desktop lifecycle step.

## Source implementation status

Added after research; the subsequent packaging status is recorded below:

- `external_urls.py`: exact HTTP(S) parsing; reject userinfo, raw control/space
  characters, backslashes, missing host and invalid ports; no URL fetch/rewrite.
- `desktop_relay.py`: generic URL request validation, exact action-only replies,
  nullable-turn identity preservation and `supports_url_elicitation` capability.
  Existing distinct attestation/verification/challenge exclusions remain.
- Windows `NativeFolderPicker.open_external_url`: trusted Claudex window origin,
  validated URL and native non-command URL dispatch. It reports dispatch only.
- Android `cockdex://external?url=...`: one URL value, trusted current Claudex
  origin, actual WebView navigation gesture, forced external `ACTION_VIEW` even
  for same-origin links. No new JS/native file or command bridge.
- URL-mode quick notification answers remain absent; full URL review is needed.

`tests/verify_url_elicitation.py` covers protocol identity/lifecycle, action-only
responses, unsafe URLs, attestation separation and mocked Windows URL dispatch.
`ExternalUrlCheck.java` tests matching pure-Java URL policy without network.
These are source/isolated tests, not live provider authentication proof.

UI integration now shows the actual server name, domain and complete literal URL
without prefetch. The Windows button waits for the native opener acknowledgement
before sending action-only consent; launch errors keep the request. Android uses
an actual-gesture external-browser anchor. Opening and submission guards prevent
duplicate tabs and repeated decisions. Unsafe/protected URL requests and old019
URL requests are read-only, including no decline/cancel action that old019 cannot
deliver. Supported generic requests retain exact decline/cancel responses.
Custom forms compatible with the older strict subset keep their existing route.

Focused UI/backend/Java checks passed. PC UI/backend was rebuilt, empty-profile
smoke tested and installed; Android debug and signed release rebuilt, debug
installed in place on emulator5558. The new frozen helper
`85bb36546f6b23813b588a7f47a12f958b6ed67565e783fc4629c28357c731b4`
passed real-engine metadata/sandbox/auxiliary/upgrade/capability probes and the
packaged schema-resource self-check. It is staged separately for the next normal
Desktop launch. Active019 was preserved. No real provider authentication or
original URL native request was proven by these tests.

### Native Android opening observation

On emulator5558, an actual ADB tap on an owned diagnostic anchor inside the
authenticated Claudex WebView opened an owned non-sensitive HTTP fixture in
`com.android.chrome`. The server received the exact path/query, including
`a%2Fb`; its user agent was not the Claudex WebView. No request occurred before
the physical tap. An unsafe `javascript:` target tapped through the same route
did not launch another activity or change the Claudex URL. The paired identity,
canonical URL and pair requests were unchanged. This proves the native opener
and gesture route, not original URL consent delivery or provider authentication.
`work/android-url-020-runtime.json` records the observation.
The owned HTTP fixture and ADB reverse were removed and Cockdex/root restored.
Chrome's first-run ad-privacy screen repeatedly became unresponsive, so closing
the one fixture tab could not be confirmed. Chrome was not wiped/force-stopped;
the report retains that cleanup limit rather than claiming a closed tab.

## Required validation before claiming support

Use an owned synthetic MCP server and non-sensitive page, not a real account
login. Confirm exact original request/reply ID and payload, native resolution,
external-browser dispatch on both platforms, no page inspection/prefetch,
decline/cancel, stale requests and duplicate decisions. Exercise an optional
completion event with a known ID plus unknown/duplicate IDs, or explicitly mark
that the current native owner does not expose it. Test same-origin URL forcing,
unsafe schemes, new-window navigation, provider/PC loopback limitations and
opening failure. Only then advance from “designed” to “supported”; no real user
verification should be automated for that test.
