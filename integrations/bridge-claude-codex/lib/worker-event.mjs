// Background system events use the same framework dispatch as peer messages.
// This adapter owns no inbox, sender registry, worker process or retry loop.
import { TextDecoder } from 'node:util';
import { failure, REASONS, RETRIES } from './outcome.mjs';

const UUID = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;
export const MAX_EVENT_BYTES = 65536;
export const EVENT_SOURCE = 'service:claudex-events';
export const WORKER_EVENT_USAGE = 'Usage: node scripts/worker-event.mjs --thread-id UUID --operation-id UUID < event.txt\nText must be UTF-8 on stdin, at most 65536 bytes. No automatic retry.\n';

const invalid = () => failure('Invalid worker event arguments or UTF-8 stdin.', 'invalid_argument');

export function readWorkerEventArgs(argv) {
  if (!Array.isArray(argv) || argv.some(value => typeof value !== 'string')) throw invalid();
  if (argv.length === 1 && argv[0] === '--help') return { help: true };
  const fields = new Map([['--thread-id', 'thread_id'], ['--operation-id', 'message_id']]);
  const parsed = {};
  for (let index = 0; index < argv.length; index += 2) {
    const field = fields.get(argv[index]);
    const value = argv[index + 1];
    if (!field || Object.hasOwn(parsed, field) || typeof value !== 'string' || !UUID.test(value)) throw invalid();
    parsed[field] = value.toLowerCase();
  }
  if (!parsed.thread_id || !parsed.message_id) throw invalid();
  return parsed;
}

export function validateWorkerEvent(input) {
  if (!input || typeof input !== 'object' || Array.isArray(input) ||
      Object.keys(input).some(key => !['thread_id', 'message_id', 'message'].includes(key)) ||
      typeof input.thread_id !== 'string' || !UUID.test(input.thread_id) ||
      typeof input.message_id !== 'string' || !UUID.test(input.message_id) ||
      typeof input.message !== 'string' || !input.message.isWellFormed() ||
      !input.message.trim() || input.message.includes('\0') ||
      Buffer.byteLength(input.message, 'utf8') > MAX_EVENT_BYTES) throw invalid();
  return { thread_id: input.thread_id.toLowerCase(), message_id: input.message_id.toLowerCase(), message: input.message };
}

export async function readWorkerEventText(input, { timeoutMs = 15000 } = {}) {
  let timer;
  const read = async () => {
    const chunks = [];
    let size = 0;
    for await (const chunk of input) {
      if (typeof chunk === 'string' && !chunk.isWellFormed()) throw invalid();
      const bytes = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
      size += bytes.length;
      if (size > MAX_EVENT_BYTES) throw invalid();
      chunks.push(bytes);
    }
    // Preserve all characters, including a leading BOM and the final newline.
    try { return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(Buffer.concat(chunks)); }
    catch { throw invalid(); }
  };
  try {
    return await Promise.race([read(), new Promise((resolve, reject) => {
      timer = setTimeout(() => { input.destroy?.(); reject(invalid()); }, timeoutMs);
    })]);
  } catch { throw invalid(); }
  finally { clearTimeout(timer); }
}

function cleanOutcome(value, messageId) {
  if (!value || !Object.hasOwn(REASONS, value.reason) || !RETRIES.includes(value.retry) ||
      ![true, false, 'unknown'].includes(value.delivered)) return null;
  const result = { delivered: value.delivered, retry: value.retry, reason: value.reason };
  if (value.record?.message_id === messageId && ['sending', 'submitted', 'failed', 'uncertain'].includes(value.record.status)) {
    result.record = { message_id: messageId, status: value.record.status };
  }
  return result;
}

function unknownOutcome() {
  return { delivered: 'unknown', retry: 'inspect', reason: 'delivery_unconfirmed' };
}

function receipt(input, result) {
  const outcome = cleanOutcome(result?.outcome, input.message_id);
  const delivery = result?.delivery;
  if (!outcome || delivery?.message_id !== input.message_id || delivery?.to?.id !== input.thread_id ||
      delivery?.to?.app !== 'codex' || delivery?.from?.app !== 'service' || delivery?.from?.id !== 'claudex-events' ||
      !['sending', 'submitted', 'failed', 'uncertain'].includes(delivery?.status)) {
    return { ok: false, source: EVENT_SOURCE, thread_id: input.thread_id, message_id: input.message_id, outcome: unknownOutcome() };
  }
  // Do not echo message bodies, error strings, paths or arbitrary transport data.
  return { ok: outcome.delivered === true, source: EVENT_SOURCE, thread_id: input.thread_id,
    message_id: input.message_id, status: delivery.status, outcome };
}

async function defaultExecute(input) {
  const { executeWorkerEvent } = await import('./bridge-service.mjs');
  return executeWorkerEvent(input);
}

/** Returns an exit code. Dependencies make tests independent of live CLI/services. */
export async function runWorkerEvent({ argv = process.argv.slice(2), stdin = process.stdin,
  stdout = process.stdout, stderr = process.stderr, execute = defaultExecute, stdinTimeoutMs = 15000 } = {}) {
  let input;
  let dispatchStarted = false;
  try {
    const args = readWorkerEventArgs(argv);
    if (args.help) { stdout.write(WORKER_EVENT_USAGE); return 0; }
    input = validateWorkerEvent({ ...args, message: await readWorkerEventText(stdin, { timeoutMs: stdinTimeoutMs }) });
    dispatchStarted = true;
    const result = receipt(input, await execute(input));
    stdout.write(JSON.stringify(result) + '\n');
    if (!result.ok) stderr.write('Worker event was not confirmed. Inspect the JSON receipt; no automatic retry was attempted.\n');
    return result.ok ? 0 : 1;
  } catch (error) {
    const outcome = cleanOutcome(error?.outcome, input?.message_id) ?? (dispatchStarted
      ? (Object.hasOwn(REASONS, error?.reason) && !error.deliveryUnknown
        ? { delivered: REASONS[error.reason].delivered, retry: REASONS[error.reason].retry, reason: error.reason }
        : unknownOutcome())
      : { delivered: false, retry: 'after_fix', reason: 'invalid_argument' });
    stdout.write(JSON.stringify({ ok: false, source: EVENT_SOURCE,
      ...(input ? { thread_id: input.thread_id, message_id: input.message_id } : {}), outcome }) + '\n');
    stderr.write('Worker event failed. Inspect the JSON receipt; no automatic retry was attempted.\n');
    return 1;
  }
}
