# Native form coverage audit: engine 26.1209.2770.0

Audited 2026-12-12 against the generated **top-level** engine schema in
`work/approval-schema-audit-2770/McpServerElicitationRequestParams.json` and
`PermissionsRequestApprovalResponse.json`. These are the actual engine's schema
outputs, not an assumed generic JSON Schema feature list.

This report deliberately distinguishes the loaded helper, staged helper, served
UI and source changes that have not yet been frozen. A capability flag does not
establish that every possible form has an end-to-end route.

## Evidence and artifact identity

`work/audit-frozen-form-020.py` reads the PyInstaller archives, extracts only
validator code objects and invokes those functions with synthetic schemas and
values. It does **not** execute frozen module startup, launch an engine, read
credentials or dispatch an approval. `work/frozen-form-coverage-020.json` records
46 probes for each artifact, including acceptance and rejection cases.

| Artifact | SHA-256 | State at audit |
| --- | --- | --- |
| `0.1.19/CodexDesktopRelay.exe` | `9d6626578bc68af7fc44758709906142db36070f7fde2e499cc9da0cdb87e5fa` | Loaded owner helper; unchanged |
| `0.1.20/CodexDesktopRelay.exe` | `a14cfc708b36a1828ffb47201d8060a8ef599a1ca521ec1c644e1f93d9d2de42` | Staged candidate, not active |

Later format-validator work in `control.py` and renderer work in `control.js`
must be validated and built separately. They do not change either hash above.

## What the actual request schema requires

The native request has three distinct schema paths:

| Mode | Actual engine declaration | Coverage obligation |
| --- | --- | --- |
| `form` | `requestedSchema` is the typed `McpElicitationSchema` | Root object with flat primitive fields and supported enum forms below |
| `openai/form`, `openaiForm` | `requestedSchema: true`, i.e. arbitrary JSON is permitted on the wire | This does not specify a finite renderer vocabulary or promise arbitrary JSON Schema support |
| `url` | URL, message and elicitation ID | Identity/browser flow; not a remote typed form |

The typed root permits `type: object`, `properties`, optional/nullable `required`
and `$schema`. Each property is a string, number/integer, boolean, single-select
enum or a string-enum multi-select array. It does **not** declare nested objects,
arbitrary arrays, references, conditional schemas, `allOf`, `not`, regex patterns,
`additionalProperties`, `multipleOf`, exclusive numeric bounds or uniqueness.

`threadId` and `serverName` are required. `turnId` is optional/nullable. The engine
explicitly describes it as correlation, not elicitation protocol identity. The
staged 020 observe change retains `None` for a standalone elicitation and answers
the exact native request ID; it does not invent a turn. Ordinary tool questions
still require a nonempty turn ID. URL/attestation/verification requests remain
outside this remote form route.

## Typed `form`: actual support matrix

“Validates” here means the frozen validator both accepts a valid value and
rejects the particular invalid value exercised. It is not a universal proof of
all inputs or an original native Desktop interaction.

| Native feature | Loaded 019 validator | Staged 020 validator | Served UI inspected at audit |
| --- | --- | --- | --- |
| Root object, required key presence, reject unknown answer keys | Validates | Validates | Renders flat fields |
| Optional/nullable `required` and absent optional constraints | Validates after normalization | Validates after normalization | Supported |
| String type and min/max length | Validates, with local 32,000-character cap | Same | Text input + length attributes |
| Number/integer type and inclusive min/max | Validates; boolean is not a number | Same | Numeric input, step and bounds |
| Boolean true/false | Validates exact JSON boolean | Same | Explicit Yes/No selection |
| Untitled single enum (`enum`) | Validates raw value | Same | Select with raw value |
| Legacy titled single enum (`enum` + `enumNames`) | Validates raw value | Same | Displays label, sends raw value |
| Titled single enum (`oneOf` + `const`/`title`) | **Gap:** unknown value accepted | Validates exact offered value | Displays label, sends raw value |
| Untitled multi enum (`items.type:string` + `enum`) | Offered values route, **gap in min/max item bounds** | Validates offered values and item bounds | Checkbox set and item-count checks |
| Titled multi enum (`items.anyOf` + `const`/`title`) | **No accepted value route** in frozen validator | Validates offered values and item bounds | Guard suppresses Accept when loaded helper lacks support flag |
| String `format: email` | **Ignored** | **Ignored** | Plain text at audited snapshot; format work in progress |
| String `format: uri` | **Ignored** | **Ignored** | Same |
| String `format: date` | **Ignored** | **Ignored** | Same |
| String `format: date-time` | **Ignored** | **Ignored** | Same |
| Defaults, title, description | Annotations, not constraints | Same | Correct-type defaults and labels rendered |
| Required string with legal empty value | Backend accepts | Backend accepts | **UI gap at snapshot:** empty required input rejected even without positive `minLength` |
| Optional explicit empty string versus absent field | Backend can distinguish | Backend can distinguish | **UI limitation:** blank optional field omitted |

The four string formats are genuine members of the native typed schema, not
arbitrary extensions. Invalid examples were accepted by both frozen artifacts.
Backend and UI agents were notified and are implementing separate corrections;
do not mark the two frozen hashes above as format-complete.

The required-empty-string issue is also a genuine typed-schema distinction:
JSON Schema `required` means key presence. It does not mean a nonempty string.
Renderer follow-up was sent to its owner; this document does not claim it is
already repaired.

## `openai/form` / `openaiForm`: extensions are not full coverage

The same validator is used for these modes. A recognized outer type currently
does not reject every unknown constraint keyword. Therefore an Accept button
is not evidence that all arbitrary schema semantics were enforced.

| Extension | Frozen 020 behavior in probes | Inspected UI route |
| --- | --- | --- |
| `pattern` | Ignored; violating string accepted | Text field can appear |
| `multipleOf`, `exclusiveMinimum` | Ignored; violating number accepted | Numeric field can appear |
| `allOf`, `not` on recognized type | Ignored; violating value accepted | Simple field can appear when outer type is supported |
| `uniqueItems` | Ignored; duplicate values accepted | Enum checkbox UI normally cannot create duplicates; no general array editor |
| `type: ["string","null"]` | Rejected | No form route |
| `$ref` without a recognized concrete type | Rejected | No form route |
| Nested objects | Recursive backend validation can accept declared children | No nested-object form renderer |
| General arrays of numbers/strings | Recursive backend validation can accept | Only enum-array renderer; no general array editor |
| `additionalProperties:true` | Extra answer keys still rejected | No arbitrary-key editor |
| Deep nesting / large forms | Bounded: validator depth 8, schema normalizer depth 16, strings 32,000, arrays 100; request/frame caps also apply | UI is not a general unbounded schema editor |

For unsupported extension schemas, an honest no-route/read-only presentation or
an explicit supported subset is preferable to claiming complete JSON Schema
validation. No extension support was added by this audit.

## Permissions and `strictAutoReview`

The actual `PermissionsRequestApprovalResponse` schema requires only
`permissions`; `scope` has native default `turn`. `strictAutoReview` is an
optional boolean/null field with this engine description:

> Review every subsequent command in this turn before normal sandboxed execution.

That field is separate from granting `network` or `fileSystem`, and separate
from selecting turn/session grant scope. The schema does not say it disables
sandboxing, elevates filesystem access or grants a tool automatically. The
generated TypeScript likewise declares it optional. Exact effects beyond the
description require native implementation/runtime evidence; this audit does not
infer them from the name.

Both frozen helpers currently require exactly `permissions` plus an explicit
`scope` of `turn` or `session`. Both reject a response that adds
`strictAutoReview:true`, `false` or `null`. Their own UI always supplies scope and
omits this field, so their ordinary grant/deny response remains valid native
protocol. This is a missing explicit strict-review choice, not a malformed
ordinary response. Neither helper silently enables or disables strict review.

The grant validator allows only requested `network`/`fileSystem` subprofiles and
requires each granted subprofile to equal the corresponding requested object;
it can omit a subprofile or return `{}` to deny. It does not expand requested
paths or network rights. No automatic-approval policy, request permissions,
runtime registry, plan, UI setting, engine, device or loaded helper was changed
for this audit.

## Implementation after the initial frozen audit

The tables above describe the previous artifact, not the rebuilt helper below.
Source now asserts the four native typed formats without normalizing submitted
strings. Only explicit `openai/form` and `openaiForm` modes select the extended
offline JSON Schema validator. Typed forms retain their strict native subset.
Nested objects/arrays, nullable alternatives and local references have structured
UI controls; the original schema remains authoritative on the backend.

The new frozen helper SHA256 is
`85bb36546f6b23813b588a7f47a12f958b6ed67565e783fc4629c28357c731b4`.
Real-engine isolated status and pending endpoints advertise
`supports_extended_forms=true` only after a packaged-resource validation self-check
passes. Both endpoints and the check passed; no model call, Desktop attachment,
original security approval or user authentication was exercised by those probes.
`work/020-relay-features.json` and `work/020-relay-probes.json` record the result.

This helper is staged separately. Active019, its registry and runtime diagnostics
were preserved byte-for-byte. External schema retrieval
and unknown custom assertion vocabularies remain unsupported. The renderer has
explicit depth/item/field bounds; regex execution has no independent time bound.

## Optional review response continuation

The latest rebuild also accepts native omitted scope (engine defaultturn) and
optional `strictAutoReview` boolean/null while preserving omission and exact
values. Shared Controller/Relay validation rejects unknown fields and grants
outside exact requested subprofiles, including boolean-versus-number substitution.
The new helper advertises `supports_strict_auto_review`; the gateway rejects an
explicit unsupported field on old019 before registering an operation. Source
regressions and the frozen capability probe passed (`work/strict-auto-review-020.json`).

The actual installed Desktop renderer derives this field from a private feature
gate, its everyday work mode and the requested network permission. It exposes
no direct user selector. Public request/thread/turn schemas omit those inputs.
Claudex therefore leaves this optional field absent by default and does not
invent a policy selector or infer the private host decision from Full access.
Its exact wire support is not a claim that the host's private automatic decision
has been replicated, nor an actual native security-approval runtime proof.
