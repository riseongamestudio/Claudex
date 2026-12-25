# Sender identity, cross-chat assessment and cleanup review

Read-only review of the installed Codex Desktop26.1209.2770.0 and the currently
installed bridge package, 2026-12-12. No messages were sent; no global plugin,
cache, AGENTS, Desktop code, security setting or transport was changed.

## G07: genuine Claude identity is still a host limitation

The live `codex_app.send_message_to_thread` tool exposes `threadId`, `hostId`,
`prompt`, `model` and `thinking`. It exposes no sender name, icon, app identity or
hide-attribution parameter. The installed Desktop native pipe's caller schema
accepts only `callerSource: "codex" | "chatgpt"`; Claude is not an accepted value.

The installed webview's `localConversation.codexDelegationUserMessage.sourceThread`
renderer builds the attribution from the transport's source thread and the host
application name. Its separate generic variant explicitly sets `appName:"ChatGPT"`.
The delegation parser knows `sourceThreadId`, optional `sourceOrbitId` and `input`,
not a verified external sender label. These facts were read from the installed
signed bundles, not inferred from an old screenshot.

The current bridge constructs a candidate `[From Claude Desktop session ...]`
notice in `lib/bridge-service.mjs:877`, but **does not send that header**:
`lib/codex-peer.mjs:4` implements `collaboratorNotice = (_header, body, _kind) => body`.
`codexPeerContent` is also payload-only. Thus old descriptions claiming that the
header establishes the current sender in the prompt are stale. Genuine provenance
is stored in delivery metadata, not in the carrier chat's chip or the unchanged
message text.

The supported provenance read is `list_received`, which matches the exact target
recipient, returns `from.app` and `from.id`, and can restrict by the exact bridge
message ID. Its implementation is `lib/received-messages.mjs:6-31`. Only the main
conversation may call this tool. This review did not read the user's delivery
ledger through a shell substitute and did not infer a sender from a quoted label.

The safe current behavior is to treat the native chip as transport context,
assess the content, and report a genuine source only when the exact bridge receipt
matches. Claudex can display its own accurate source if it reads this supported
receipt; that cannot remove or replace the separate native Codex Desktop chip.

There is no supported complete fix for the native chip in this installed host.
A real fix requires a host API that accepts independently verified provenance and
renders an external-source label, or an explicit host option to suppress transport
attribution. An adapter may capability-detect that future API, but must not invent
its fields now. Changing callerSource/source thread IDs, altering signed UI code,
or sending Claude AI text through the human native-input route would not satisfy
the user's requirement honestly. Prepending text could clarify the content but
would neither fix nor hide the chip and would violate the bridge's current
payload-only promise; it is not presented as a completed solution.

## G16: plugin-default assessment is distributed; platform-wide authority is not

The canonical plugin's `scripts/mcp.mjs:467-474` includes MCP initialize
instructions to assess every incoming coordination request, use the user's goal,
scope and standing delegation, continue authorized follow-ups, and avoid blanket
direct-resend refusals. The same directions are in `skills/bridge/SKILL.md`.

Both files are included in `scripts/manifests.mjs:14-24`'s COMMON_RUNTIME_FILES.
The plugin manifest registers both the skill folder and this MCP server. A normal
installation of this package therefore carries those assessment directions; it
does not need an additional user-created AGENTS file to carry them.

Current canonical, Codex cache and the configured Claude cache agree on SHA256:

| File | SHA256 |
| --- | --- |
| `scripts/mcp.mjs` | `7ee902a2f3f7a4e308397a42eb21c11c9160b0d40a1d0706f80bb32b1e05aa80` |
| `lib/codex-peer.mjs` | `99936d3054d9b63facd317491a911010340dd8dc9277c14bbd506a03ee4dc7a9` |

The configured Claude installation is cache
`1.2.2-codex.20261210041738452`; older cache directories also exist but were not
assumed active merely because they exist. This proves installed file agreement,
not that an already-running MCP server reloaded them at a particular instant.
`node --check` passed for the canonical MCP entrypoint and peer-framing module.

The user's standing authorization currently exists in
`%USERPROFILE%/.codex/AGENTS.md`; this session receives the same instructions.
It applies to legitimate desktop coordination here. A plugin cannot manufacture
that user's consent on a new machine, override a host's mandatory approval policy,
or guarantee every unrelated chat will follow its text. Assessment should be the
plugin default; executing new work still follows the actual user goal and valid
permissions. Do not mark this as a universal Codex platform behavioral guarantee.

No automatic bridge acknowledgments or resend loops are required. A successful
accepted delivery must not be resent merely to test identity.

## G17: distinguish a cleanup workflow fix from changing mandatory review

The current supplied user instructions and on-disk AGENTS require explicit
absolute-path inspection, native file tools or PowerShell, and narrow
`Remove-Item -LiteralPath` cleanup. They forbid default Explorer cleanup and
correctly distinguish a tool-policy rejection before execution from an actual
Windows/NTFS failure. Root's current work already has actual literal-file and
empty-folder deletion evidence; this review did not create redundant files merely
to repeat it.

An app/plugin cannot make all recursive deletes pass a separate mandatory tool
reviewer, and must not route around a rejection. A broad `Full access` setting does
not establish that a blocked command ran. The implementable behavior is the
explicit bounded cleanup path and accurate error reporting, not a promise to
remove every future approval gate. If other sessions still claim NTFS denied a
pre-execution rejection, inspect that exact tool result and fix the diagnosis.

## Completion classification

| Requirement | Current conclusion |
| --- | --- |
| G07 genuine Claude label in native Codex Desktop | Unachieved: installed host has no supported sender/hide parameter. Requires host capability, not a local identity rewrite. |
| G16 plugin assessment without per-user extra configuration | Present in canonical package, installed Codex/Claude caches and install manifests. Actual global behavior across all hosts cannot be guaranteed. |
| G17 narrow authorized cleanup through tools, accurate rejection diagnosis | Workflow guidance is present and root has real cleanup evidence. Removing mandatory policy gates is neither implemented nor implied. |

This review intentionally made no misleading transport change to turn an
unachieved host requirement into a green local test.
