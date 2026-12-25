# Claudex 0.1.45

- Integrated the former CodexWatch recovery behavior into Claudex.
- Added Settings → Tự tiếp tục công việc, enabled by default.
- Recovery uses the native Desktop connection, exact owner/thread/turn checks,
  durable once-only receipts, and never retries uncertain sends.
- A retry for a failed turn with an error-stopped goal reactivates that goal
  through the native goal API before sending the retry; a user-paused goal is
  left untouched.
- Long-running turns produce alerts only; approvals, cancellations and active
  goals are never auto-submitted.
- Search now handles active appended rollouts and preserves exact annotation
  rendering and two-line collapsed messages.
