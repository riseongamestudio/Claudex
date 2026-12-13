# Cockdex 0.1.35

Markdown tables now render as real tables in conversation messages, including
the one-column viewer list that previously displayed literal pipes and divider
dashes. Headers, aligned columns, bold text, links and inline code retain their
formatting. Escaped pipes and incomplete code remain visible; code fences are
not converted into tables. Rendering uses text nodes and approved HTTP(S) links,
not message HTML.

Cells wrap long addresses and paths within phone widths. The isolated actual
DOM renderer was checked at360px and390px with one-column and long three-column
tables; neither overflowed horizontally. This measures layout, not physical
phone paint.

Model and reasoning selectors use compact labels and the existing full catalog
dialog, where the complete model name and reasoning description wrap. Unavailable
native controls remain visibly disabled with their actual reason; this release
does not pretend that a packaged helper has already been activated.

This is a Windows/backend UI release. Android034/code27 remains current and gets
the message-rendering change from its connected PC after refresh. Native helper032
and optional worker-ingress settings are unchanged.
