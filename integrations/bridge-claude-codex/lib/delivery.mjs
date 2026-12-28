export const NATIVE_WRITE_WARNING = 'Claude native socket write completed, but the receiving session has not confirmed acceptance or started a turn. Keep this message_id. Do not resend, including with a new ID or another route; inspect the receiving conversation and list_deliveries.';

// Older writers saved these receipts as submitted. Project them honestly without
// rewriting history or allowing the same reservation to dispatch again.
export function nativeClaudeWriteUnconfirmed(record) {
  return record.route?.to?.kind === 'claude' && record.receipt?.status === 'written' &&
    record.receipt.acknowledged === false && record.receipt.method !== 'claude_mod';
}

/** Public projection only; the durable record and transport receipts stay internal. */
export function publicDelivery(record) {
  const endpoint = ({ kind, id, host_id }) => ({ app: kind, id, ...(host_id ? { host_id } : {}) });
  const error = record.error;
  const receipt = record.receipt;
  const unconfirmed = nativeClaudeWriteUnconfirmed(record);
  const acceptedIntoQueue = record.status === 'submitted' &&
    (receipt?.status === 'queued' || receipt?.queue_id || receipt?.queueId);
  return {
    message_id: record.id, from: endpoint(record.route.from), to: endpoint(record.route.to),
    message: record.message, status: unconfirmed ? 'uncertain' : record.status,
    ...(unconfirmed ? { confirmation: 'unconfirmed', transport: 'claude_native', warning: NATIVE_WRITE_WARNING } : {}),
    ...(acceptedIntoQueue ? { accepted_into_queue: true } : {}),
    // `codex queue` only stores it: no one has read it, and a working turn does not.
    ...(acceptedIntoQueue && receipt.method === 'queue' ? { read_when: 'next_turn' } : {}),
    ...(typeof record.manual === 'boolean' ? { manual: record.manual } : {}),
    created_at: record.createdAt,
    ...(record.updatedAt !== undefined ? { updated_at: record.updatedAt } : {}),
    ...(error !== undefined && error !== null ? { error: typeof error === 'string' ? error
      : typeof error.message === 'string' ? error.message : JSON.stringify(error) } : {}),
  };
}
