# Cockdex 0.1.33

Conversation search now retains a bounded in-memory index of visible message text.
Repeated searches and paging reuse that index instead of rebuilding native metadata
and scanning all indexed records each time. Only one admitted index/query job runs
at a time; obsolete requests from the same search view leave the queue without work.

The cache is tied to exact thread/history/file identity, admitted prefix digest and
the independently verified bridge-provenance generation. Rewrites, replacements,
ambiguous proofs and partial text never silently become complete search results.
Large histories use an explicit complete uncached fallback when the cache cap is
exceeded. There is no persistent search database and no hidden analysis/tool index.

A read-only source probe of the actual Cockdex chat, with 29,735 indexed entries in
a 508 MB source file, measured about 6.9 seconds to build the index and 31–35 ms for
three subsequent queries, retaining about 5.9 MB of indexed data. The initial Session
parse took another 5.2 seconds in that separate probe process. These measurements
do not prove every live cold start or append will have the same latency.

The first scan and full-prefix validation after changes still cost time. A busy chat
may need a bounded retry when source/provenance changes during a read. Closing a
view does not guarantee server cancellation: one finite index build may finish for
reuse; a newer query supersedes older requests using a view-scoped sequence token.

Native helper032 and Android025 are unchanged. Native helper activation remains a
separate coordinated Desktop reload, preserving other chats, jobs and identity.
