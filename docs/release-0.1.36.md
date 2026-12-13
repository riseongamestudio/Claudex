# Cockdex 0.1.36

Chat and agent messages now mirror their side rails and fold controls. Only the
sender name is underlined. Search and status use compact icons. A floating
arrow returns to the latest message without moving the reader when new content
arrives. Recent chats have a single heading.

The command palette keeps local aliases when Codex supplies an empty alias
list. /copy previews the latest loaded assistant answer. /export previews the
loaded user and assistant text without attachments, tool output or collaborator
events. Copy is explicit. Where the client supports a save picker, Markdown can
also be saved to a chosen file.

The new relay supports /fast using the current model's advertised service
tiers. A change applies to subsequent turns. The settings readback accepts the
engine's explicit default sentinel after reset and checks other settings.
These controls require the updated relay to be active. Updating the Windows
backend alone does not activate it in a running Codex Desktop session.

Android 0.1.34 receives the web interface from the connected Windows host.
