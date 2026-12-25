# Claudex 0.1.24 — Windows and bridge provenance

Claudex now displays a verified Claude or Codex author separately from the chat
that transported the message. An ordinary inter-chat message without a matching
receipt retains its transport label. Missing, conflicting or withdrawn evidence
does not leave a stale author label in cached expanded messages.

The optional bundled `integrations/bridge-claude-codex` is a locally maintained
MIT-licensed candidate based on upstream bridge 1.2.2. Its version is
`1.2.3+cockdex.20261212`, not an upstream release. Its normal installer ships the
publisher and guidance; an extra per-user AGENTS file is not needed. From its
directory, run `node scripts/install.mjs --claude` to update the sending side.
Existing live Claude processes load it at their next normal restart. It records
only exact public display bindings after a successful authorized native send;
it does not change the message, caller, permission, delivery or retry semantics.

Known old bridge prefaces are hidden only when both the complete original native
text and the remaining original message match independently verified hashes.
The authoritative transcript and native Codex sender chip remain unchanged.
The installed Codex host exposes no supported author/hide field for that chip.

Validation: 95 Python suites and 33 JavaScript suites passed, including 39
publisher failure/delayed-flush cases. Two original historical Claude messages
were matched using this main chat's supported `list_received` tool, then read
through the original native history/full-message projection. Frozen backend and
WebView2 smoke tests passed. The installed PC renderer also displayed those
original Claude items correctly at446/986px with no horizontal overflow, and an
actual Main peer retained its ordinary transport fallback. These results do not certify a future live Claude
send: no Claude session was live during this verification.

This is a Windows-only release. Android remains 0.1.23/code24 with its existing
signed APK; the updated chat renderer is served by the PC. The worker CLI and
active Relay are unchanged. Updating Claudex does not require restarting Codex.
