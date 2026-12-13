# Slash command registry 032

Status: implemented source candidate032, pending Root build and runtime acceptance. `app/native_command_registry.py`, `app/native_thread_controls.py`, the control service/relay and command UI implement the bounded registry, catalogs and actions described below. The broader route inventory also includes explicitly unavailable commands; a listed native method is not a claim that its UI exists. A slash command must never become an ordinary model prompt by fallback.

## Evidence

- Installed engine26.1209.2770.0 SHA `c30054e1e11e6362f1f4f30ae50b0100cfc37fc5c5ff47a81ba541532fbbd8ef`. Exact public experimental schemas are in `work/thread-controls-protocol031-experimental`.
- [Official CLI command enum](https://raw.githubusercontent.com/openai/codex/main/codex-rs/tui/src/slash_command.rs), read2026-12-13. Current upstream CLI source is a separate surface and may be ahead of the installed Desktop.
- [Official Desktop slash reference](https://learn.chatgpt.com/docs/reference/slash-commands.md), read2026-12-13. Desktop availability depends on platform and access; CLI enumeration does not establish Desktop parity.
- Read-only installed `app.asar` inspection did not locate a slash registry. No claim that all upstream CLI commands appear in this installed Desktop UI. Native method presence below is confirmed from the installed engine's generated `ClientRequest.json`, not from guessed private renderer RPCs.

## Registry behavior

Each command record has name, aliases, localized description, argument grammar/examples, category, availability and reason, thread requirement, busy policy, confirmation scope, native read/action method, and destination UI. Search `/` by name/alias/description. Show supported actions first and explain unavailable capabilities; do not silently limit the menu to two entries. Skills and presets come from actual catalogs.

Unknown or unavailable commands retain composer text and attachments. UI commands open their actual panel. Writes use the current authenticated human-control transport, exact thread/epoch/operation UUID, durable no-replay receipt, explicit user click, and native readback. Never expose a generic RPC/config/command-execution endpoint. Existing broad feature authorization does not itself execute a review, permission change, OAuth flow, install, upload, or destructive action.

Implemented discovery uses POST `/api/control/chat-controls/commands` with `{thread_id}` and the optional `native_chat_commands` capability. POST `/api/control/chat-controls/query` accepts only `{thread_id,catalog,cursor?,limit?}` and the fixed catalogs `permissions`, `modes`, `hooks`, `skills`, `mcp`, `apps`, `plugins`, `usage`, `terminals`. Catalog pages are at most50 items; responses omit credentials, MCP URLs/tool payloads and terminal command lines. Neither endpoint accepts a caller-selected RPC method or arbitrary native parameters. Discovery does not start an engine or inference; unverified owning connections report unavailable.

## First native action batch

| Command | Arguments and exact route | Scope and busy behavior |
| --- | --- | --- |
| `/rename` | Bounded nonempty title; `thread/name/set {threadId,name}`; readback `thread/read.thread.name` | Selected chat title; active allowed |
| `/plan` | Native `collaborationMode/list`; `thread/settings/update {threadId,collaborationMode:{mode:"plan" or "default",settings:{model:<preserved>,reasoning_effort:<preserved>,developer_instructions:null}}}` | Select native built-in mode instructions; preserve model/provider/rights; reject active for this first client implementation |
| `/permissions` | `permissionProfile/list {cwd,limit,cursor}`; expose only `allowed:true` IDs; `thread/settings/update {threadId,permissions:<selected ID>}` | Intentional profile change for subsequent turns; verify requested profile and preserve unrelated settings; no arbitrary approval/sandbox JSON |
| `/review` | `review/start {threadId,delivery:"inline",target:...}`; target type `uncommittedChanges`, `baseBranch` with branch, `commit` with SHA, or `custom` with instructions | Actual inference, selected chat; reject active; verify returned `reviewThreadId` and turn; uncertain response never auto-resends |

Plan's nested settings fields are required by the installed schema. Preserve current model/effort. Selecting a mode intentionally selects its native built-in instructions, replacing any previous mode instruction override; the form states this explicitly. The installed `ThreadSettingsUpdateParams` schema defines `developer_instructions:null` as “use the built-in instructions for the selected mode”. Native resume returns the effective instruction text, so a null request can legitimately read back as a string. Verify the selected mode/model/effort and typed instruction field, without comparing that expanded string to null or copying the prior effective Plan instructions into Default. Permissions is deliberately different from ordinary configuration: its requested permission profile and derived sandbox change, while unrelated approval/reviewer/model/mode settings remain checked. A typed command without arguments opens a picker/preview rather than silently choosing a permission profile or starting review.

## Continue an interrupted native turn

Continue is a separate `resume_interrupted` action, not the `/resume` chat picker. Read status returns `resume:{available,reason,turn_id,epoch}`. The action requires the exact `expected_turn_id`, an idle native chat with no incomplete goal, and the latest interrupted turn or an explicitly retryable native failure. Active, stale, quota/usage/billing and unverified states remain unavailable. Retry classification follows the inspected installed Desktop behavior; generic failures are not automatically treated as resumable.

Under the action lock, the backend checks the latest native turn and eligibility twice, then sends only the public `turn/start {threadId,input:[],turnTrigger:"resume_interrupted_task"}`. It does not replay history, append a prompt, supply settings overrides or use private renderer dispatch. The returned new turn ID must be nonempty and differ from the interrupted turn. The public API has no atomic `expectedTurnId`/`ifIdle` compare-and-swap: another client can change state after the final read. This remaining public-API race is documented, not claimed eliminated. A start acknowledgment is not task completion; uncertain dispatch is never automatically resent.

Installed UI inspection and synthetic native protocol tests establish the payload and eligibility implementation. No Continue action or other new032 native mutation has yet been exercised against a live user chat by this checkpoint.

## Common commands and genuine routes

The candidate currently enables rename, plan, permissions, review and archive actions in addition to existing compact/model/goal controls; bounded catalogs and existing context/cwd/agent/new/resume/help UI are wired. Entries such as fork, fast, cd, stop/clean, config, memories and export below remain explicit unavailable explanations. Their public routes are inventory for later reviewed work, not implemented action claims.

| Commands | Category and route | Required behavior |
| --- | --- | --- |
| `/compact` | Existing native `thread/compact/start` | Reject active; acknowledgment differs from observed completion |
| `/goal` | Existing `thread/goal/get`, `thread/goal/set`, `thread/goal/clear` | User origin; objective/budget/status controls; clear confirmation |
| `/model`, `/reasoning` | `model/list`, `thread/settings/update` | Actual catalog model/effort; future turns; preserve unrelated fields |
| `/status`, `/context` | Existing context/status UI; `thread/read`, observed usage, `account/rateLimits/read` | Last input/context window and lifetime totals remain separate |
| `/pwd`, `/cwd` | `thread/read` | Display exact selected cwd; no shell or directory change |
| `/usage` | `account/rateLimits/read`, `account/usage/read` | Actual owning connection account; never substitute another pool account |
| `/agents`, `/subagents` | Existing verified ancestry picker; optional `thread/list` ancestor filter | Exact existing UUIDs and native nicknames; no path-to-identity guessing |
| `/mcp` | `mcpServerStatus/list` with threadId, paging/detail | Read inventory; login subcommand needs explicit `mcpServer/oauth/login` flow, not automatic browser/login |
| `/apps` | `app/list`, `app/installed` | Native catalog, bounded cursor; no token/auth fields |
| `/plugins` | `plugin/list`, `plugin/installed` | Native catalog; install/uninstall are separate explicit actions |
| `/hooks` | `hooks/list {threadId}` | Read only first; management needs a separately reviewed native/config UI |
| `/skills` | `skills/list` for selected cwd | Actual skill choices; selecting inserts the explicit native skill reference |
| `/archive` | `thread/archive {threadId}` | Explicit selected chat; readback; no file deletion |
| `/resume` | Existing picker, `thread/list`, explicit `thread/resume` | Choose an existing chat, preserve native settings; no second engine recipient |
| `/new`, `/chat`, `/clear` | Existing New Chat flow, `thread/start` | Explicit new chat; retain optional first message; clear does not delete history; reject active initially |
| `/fork` | `thread/fork {threadId,...}` | Explicit new chat from verified source; inherit native settings; no arbitrary config override; reject active |
| `/fast` | Model catalog service tiers, `thread/settings/update serviceTier` | Only actual advertised tier; disclose scope/cost before selection |
| `/ps` | `thread/backgroundTerminals/list` | Selected thread terminals, not global OS processes |
| `/stop`, `/clean` | `thread/backgroundTerminals/clean` | Explicit selected-thread terminal cleanup; distinct from turn interrupt; never stop Unity/devices/services globally |
| `/cd` | `thread/settings/update cwd` | Validated directory and explicit workspace choice; preserve rights; reject active |
| `/config`, `/debug-config` | `config/read` | Sanitized structured fields only; no raw auth/env/secrets editor |
| `/memories` | `memory/status`, `thread/memory/read`, `thread/memoryMode/set` | Catalog/native enum picker, selected-thread mode; global reset excluded |
| `/approve` | `thread/approveGuardianDeniedAction` | One exact denied action; mandatory native approvals remain; never blanket permission |
| `/experimental` | `experimentalFeature/list` | Read first; global enablement requires separate explicit action |
| `/feedback` | Existing feedback UI; `feedback/save`, `feedback/upload` | Show exact sharing preview; never automatically upload logs |
| `/project` | `project/list`, `project/read`, new-chat project picker | Exact project selection; no project deletion |
| `/copy`, `/export`, `/mention` | Client clipboard, visible transcript download, file/attachment picker | Local UI operations; no implicit private filesystem exposure |
| `/diff` | Future fixed bounded Git-read adapter | No generic `command/exec`; disable external diff/textconv; until tested, explain unavailable |
| `/help` | Registry search/help | Show arguments, current availability, exact action and examples |

## Platform and client-only inventory

These entries are still visible in help with their surface and availability reason. Listing them is not a promise that a public native route exists or a reason to forward their text to a model.

| Commands | Classification |
| --- | --- |
| `/persistent` | Desktop/model-gated capability. No dedicated public persistent-mode RPC verified; Goal API alone does not prove equivalent semantics. |
| `/voice` | Public realtime start/stop/audio methods exist; requires an actual microphone/streaming UI, explicit capture consent and platform capability. No text-only voice alias. |
| `/side`, `/btw` | Desktop side-chat capability; ephemeral fork is only a candidate and requires separate semantics/lifecycle tests. |
| `/worktree` | Needs a verified Desktop/worktree workflow. `thread/fork` alone does not create a Git worktree. |
| `/cloud`, `/cloud-environment`, `/local` | Desktop environment routing; info/status methods do not prove chat migration capability. |
| `/ide`, `/ide-context` | Requires genuine IDE context registration; do not fabricate context from arbitrary files. |
| `/pin` | Use an existing supported Desktop pin connector if available; do not write private state DBs. |
| `/pet`, `/pets`, `/theme` | Existing Cockdex presentation settings may be exposed with explicit Cockdex scope; TUI/Desktop semantics differ. |
| `/delete`, `/logout` | Public native methods exist but destructive/account-wide scope needs separate reviewed confirmation, outside the first032 action batch. |
| `/presets` | Native/catalog-backed reusable prompt UI; do not invent custom command contents. |
| `/daybreak` | Feature/account-gated; no verified matching public settings-update field for an existing chat in this inventory. |
| `/keymap`, `/vim`, `/title`, `/statusline`, `/raw`, `/tui` | Terminal-local configuration or presentation; no silent Desktop-global mutation. |
| `/setup-default-sandbox` | Native setup/provisioning; not a permission-picker alias and never implicit. |
| `/import` | Separate migration workflow; not a current-chat read action. |
| `/app`, `/dot` | Surface navigation; no guessed launch/deep-link route or alternate recipient. |
| `/quit`, `/exit` | Client-local close action only with explicit Cockdex scope; never terminate Desktop, native jobs or global services by alias. |
| `/init`, `/recap` | CLI actions that may generate content/files; do not implement as fake prompt aliases. Need a real explicitly reviewed action/workflow. |
| `/daemon`, `/rc`, `/remote` | CLI/remote-server lifecycle; not a way to replace the existing Desktop owner. |
| `/warnings`, `/rollout` | Diagnostics/read-only UI; expose bounded selected-thread metadata and redact private details. |
| `/test-approval`, `/debug-m-drop`, `/debug-m-update` | Test/debug-only commands; unavailable in normal user registry. |

This covers the current upstream CLI enum plus documented Desktop-only additions and explicit Cockdex help/context aliases. Aliases `cwd→pwd`, `clean→stop`, `pet→pets`, and `remote→rc` share metadata while preserving any platform-specific description. An implementation can expose an unavailable command with a concrete reason without pretending it executed.

## Backend acceptance contract

- Extend only the optional structural protocol contract for selected methods/types. Keep core protocol, sandbox and provenance checks unchanged; no SHA-only compatibility gate.
- Preserve provider, cwd, sandbox, active profile, approval/reviewer, tier and plugins unless that exact setting was deliberately selected. Readback and uncertain receipts remain honest.
- A fresh empty chat may lack a rollout baseline. Do not set a goal, inject history or create a second engine just to make settings work.
- Bound native catalog pages/cursors and sanitize fields. Method presence is not proof of enabled access or a live successful call; retain native rejection details as availability reasons.
- Read-only command discovery starts no inference, child engine, OAuth, cloud job or installation. Mutating commands run only on an explicit human action in the intended UI.
- Dynamic menu filtering must not clear drafts. Busy errors keep input; unrecognized commands do not fall through to send.
- Source tests cover parser/aliases, dynamic availability, exact thread/epoch/operation receipts, native mode instruction normalization and preserved unrelated settings, busy behavior, stale UI responses and no uncertain replay. `verify_native_commands032.py` and `verify_native_resume032.py` use synthetic native responses; command forms and Continue UI tests use DOM fixtures. An additional isolated installed-engine probe exercised source032 Plan→Default with strict rights readback and no inference: `work/composer-032/actual-plan032-normalization.json`. It confirms null→built-in string normalization in both modes. This is not a live user-chat test or a rebuilt frozen-helper acceptance claim. Native race exclusion and production activation remain unproven.

The implementation remains a source candidate until Root's build and separate runtime validation. This documentation update does not activate it, mutate a live chat, change permissions, start inference, stage a helper or authorize a restart. Original engine, sandbox, provenance and mandatory approval gates remain in place.
