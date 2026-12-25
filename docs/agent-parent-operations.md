# Agent operations through the verified parent

The native owner does not offer Claudex a direct child-input/Stop/approval API.
An agent's composer therefore uses `desktop-agent-parent`: the server resolves
authoritative ancestry, verifies the selected child and expected parent, and
sends a transparent user request to that exact Desktop parent. Client IDs are
expectation assertions, never routing authority. Images and uploaded files keep
their child-scoped ownership checks before parent forwarding.

Ordinary Send asks the parent to forward the user's exact content through its
own supported collaboration tools. The separate **Yêu cầu dừng qua chat cha**
button appears only while the selected agent is running and its parent route is
ready. It submits `action:send`, `agent_operation:interrupt`, the two expected
bindings, and no extra text or attachments. The server produces a fixed request
containing the actual child UUID and agent path, asking the parent to verify
that child and use its supported `interrupt_agent` tool. It does not interrupt
the parent, call a direct child API, stop a process, or bypass mandatory review.

`can_interrupt:false` and `can_respond:false` remain unchanged. The new
`can_request_agent_interrupt` capability describes parent request admission,
not a direct host operation. Unsupported approval/response types are not
converted into fabricated native decisions.

Stop-request receipts include `agent_operation:interrupt` and
`parent_admission_only:true`. The UI says that the parent received the request
and that the child has not yet been confirmed stopped. It preserves the user's
message draft and keeps the routed receipt even if similar child text appears.
Double clicks are blocked; an uncertain result is never automatically resent.
Actual completion requires the parent collaboration tool's real result and
corresponding observed child state, separately from the native parent receipt.

Focused source tests cover correct and changed ancestry, malformed operation
payloads, exact parent-only transport, preserved drafts, a snapshot containing
the agent without switching to direct input, and uncertainty/deduplication.
Those source suites did not perform live parent/child operations. Separate
installed Windows0.1.23 runtime now passed: a physical Send to the existing
Noether child produced the transparent native parent envelope, root used its
supported followup tool, and that child returned `PARENT_ROUTE_023_ACK`.
For Stop, the child performed only a disposable bounded sleep; the actual UI
request reached root, `interrupt_agent` returned previous_status=running, and
`list_agents` independently reported interrupted. The unrelated parent/jobs
were untouched. The draft survived, ordinary input became usable after parent
admission, and the receipt still correctly said that admission alone did not
confirm the child stopped. Evidence: `work/agent-parent-operations-native-023.json`.

## Cross-chat receipt rule

When chat A receives a valid message from chat B, chat A must acknowledge receipt promptly, even when it has no answer or action to send yet. The acknowledgement is a short signal such as `Đã nhận từ chat B, đang xử lý.` and identifies the sending chat when that identity is available. It is a receipt only and does not claim completion, approval, or an answer.

Chat A sends at most one receipt for one incoming message or operation ID. Chat B waits for that receipt before sending another copy. If no receipt arrives, the sender may retry only after checking the delivery receipt or confirming a dispatch failure, reusing the same operation ID. A missing answer is not proof that the message was lost, and repeated unconfirmed sends are prohibited.
