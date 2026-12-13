# Cockdex 0.1.28 — shared conversation performance

Windows backend/shared interface update; Android remains0.1.25/code26.

- Keep unchanged transcript rows untouched during reconciliation. Reuse keyed
  nodes without rewriting their attributes or repeatedly indexing a live DOM
  collection. Insertions, reordered rows and actual content changes still render.
- Skip transcript geometry scans when an ordinary update follows the bottom of
  the conversation. Reading older history, prepending history and preserving a
  visible answer form retain their existing anchor behavior.
- Keep the entire loaded history, focus/selection, drafts and expanded content.
  This optimization does not shorten messages or replace history with previews.

Regression coverage includes5,000 loaded units, zero unchanged DOM mutations,
reorder/insert/remove/prefix changes, pending questions and prepend/reading state.
Host JSDOM timings are diagnostic evidence, not Android input-to-paint latency.
The earlier API36.1/provider159 rendering investigation remains open. Optional
worker-host ingress remains disabled; no Relay, WAL or chat-history migration is
part of this release, and Codex does not need to restart.
