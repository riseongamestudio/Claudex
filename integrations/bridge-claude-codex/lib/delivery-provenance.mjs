// Optional public author projection. Never reads the private bridge ledger.
import fs from 'node:fs/promises';
import { constants } from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import crypto from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import { codexHome } from './codex-settings.mjs';

export const ISSUER_VERSION = '1.2.25';
const UUID = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
const ID = /^[A-Za-z0-9_-]{1,256}$/;
const HEADER_BYTES = 65536, TAIL_BYTES = 4 * 1024 * 1024;
const digest = value => crypto.createHash('sha256').update(value).digest('hex');
const utf8 = value => new TextDecoder('utf-8', { fatal: true }).decode(value);
// Python str.strip(), used by the authoritative native reader, differs from JS
// trim(): it keeps BOM and strips C0 separators and NEXT LINE.
const strip = value => value.replace(/^[\u0009-\u000d\u001c-\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+|[\u0009-\u000d\u001c-\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$/gu, '');

// Validate keys lexically before JSON.parse (which otherwise silently takes the
// last duplicate). Strings are decoded with JSON.parse, so escaped key aliases
// are duplicates too. The final parse remains the JSON grammar authority.
function strictJson(text) {
  let at = 0;
  const whitespace = () => { while (/[\t\r\n ]/.test(text[at] ?? '') && at < text.length) at++; };
  function string() {
    const start = at++;
    while (at < text.length) {
      if (text[at] === '\\') { at += 2; continue; }
      if (text[at++] === '"') return JSON.parse(text.slice(start, at));
    }
    throw new Error('Incomplete JSON string');
  }
  function value(depth = 0) {
    if (depth > 64) throw new Error('JSON nesting bound');
    whitespace();
    if (text[at] === '"') { string(); return; }
    const kind = text[at];
    if (kind === '{' || kind === '[') {
      at++; whitespace();
      const end = kind === '{' ? '}' : ']';
      const keys = new Set();
      if (text[at] === end) { at++; return; }
      while (at < text.length) {
        if (kind === '{') {
          if (text[at] !== '"') throw new Error('Invalid JSON key');
          const key = string();
          if (keys.has(key)) throw new Error('Duplicate JSON key');
          keys.add(key); whitespace();
          if (text[at++] !== ':') throw new Error('Invalid JSON separator');
        }
        value(depth + 1); whitespace();
        if (text[at] === end) { at++; return; }
        if (text[at++] !== ',') throw new Error('Invalid JSON separator');
        whitespace();
      }
      throw new Error('Incomplete JSON container');
    }
    const start = at;
    while (at < text.length && !/[\s,}\]]/.test(text[at])) at++;
    if (at === start) throw new Error('Invalid JSON value');
  }
  value(); whitespace();
  if (at !== text.length) throw new Error('Trailing JSON data');
  return JSON.parse(text);
}
const stopped = ({ signal, deadline }) => {
  if (signal?.aborted || Date.now() >= deadline) throw new Error('Projection observation expired');
};
const pending = message => Object.assign(new Error(message), { code: 'PROJECTION_PENDING' });

async function noLinks(filename, options, create = false) {
  const absolute = path.resolve(filename), parsed = path.parse(absolute);
  let current = parsed.root;
  for (const part of absolute.slice(parsed.root.length).split(path.sep).filter(Boolean)) {
    stopped(options);
    current = path.join(current, part);
    if (create) {
      try { await fs.mkdir(current, { mode: 0o700 }); } catch (error) { if (error.code !== 'EEXIST') throw error; }
    }
    const info = await fs.lstat(current);
    if (info.isSymbolicLink() || (current !== absolute && !info.isDirectory())) throw new Error('Unsafe projection path');
  }
}

async function readAt(handle, offset, size) {
  const bytes = Buffer.alloc(size);
  const { bytesRead } = await handle.read(bytes, 0, size, offset);
  if (bytesRead !== size) throw new Error('Rollout changed during observation');
  return bytes;
}

async function rolloutStat(handle) {
  // NTFS file IDs exceed Number's exact integer range. Rounded IDs plus an
  // identical creation tick can make a replacement file match the baseline.
  const exact = await handle.stat({ bigint: true });
  if (!exact.isFile() || exact.size <= 0n || exact.size > BigInt(Number.MAX_SAFE_INTEGER)) throw new Error('Missing or oversized rollout');
  return { size: Number(exact.size), dev: exact.dev.toString(), ino: exact.ino.toString(),
    birthtimeNs: exact.birthtimeNs.toString(), mtimeNs: exact.mtimeNs.toString() };
}

async function openRollout(filename, recipient, options) {
  await noLinks(filename, options);
  const handle = await fs.open(filename, constants.O_RDONLY | (constants.O_NOFOLLOW || 0));
  try {
    const stat = await rolloutStat(handle);
    const prefix = await readAt(handle, 0, Math.min(stat.size, HEADER_BYTES));
    const newline = prefix.indexOf(10);
    if (newline < 0) throw new Error('Incomplete session header');
    const header = strictJson(utf8(prefix.subarray(0, newline)));
    if (header.type !== 'session_meta' || header.payload?.id !== recipient) throw new Error('Session header mismatch');
    stopped(options);
    return { handle, stat, header: prefix.subarray(0, newline + 1) };
  } catch (error) { await handle.close(); throw error; }
}

// Creation provenance is distinct from live ownership. Only an exact, active
// rollout can make a sleeping Desktop chat eligible for a native Desktop wake.
export async function originalDesktopChat(id, env, signal) {
  if (!UUID.test(id)) return false;
  const home = codexHome({ env });
  const options = { signal, deadline: Date.now() + 2000 };
  // The configured sessions root may itself be a Windows storage junction.
  // Resolve only this root for a read-only check. Refuse links below it.
  const root = await fs.realpath(path.join(home, 'sessions'));
  const filename = await findRollout(home, id, options, root);
  const opened = await openRollout(filename, id, options);
  try {
    const meta = strictJson(utf8(opened.header)).payload;
    return meta.source === 'vscode' && /^(codex|chatgpt) desktop$/i.test(meta.originator);
  } finally { await opened.handle.close(); }
}

// Enumerate only documented session/archive trees, with explicit depth and work caps.
async function findRollout(home, recipient, options, activeRoot) {
  const found = [], budget = { directories: 0, entries: 0 };
  async function visit(directory, depth) {
    stopped(options);
    if (++budget.directories > 1024) throw new Error('Session directory bound');
    try { await noLinks(directory, options); } catch (error) { if (error.code === 'ENOENT') return; throw error; }
    const stream = await fs.opendir(directory);
    for await (const entry of stream) {
      stopped(options);
      if (++budget.entries > 16384) throw new Error('Session entry bound');
      if (entry.isSymbolicLink()) throw new Error('Linked session entry');
      if (entry.isDirectory() && depth < 3 && /^\d{2,4}$/.test(entry.name)) await visit(path.join(directory, entry.name), depth + 1);
      else if (entry.isFile() && entry.name.endsWith(`-${recipient}.jsonl`) && entry.name.startsWith('rollout-')) found.push(path.join(directory, entry.name));
    }
  }
  await visit(activeRoot ?? path.join(home, 'sessions'), 0);
  if (!activeRoot) await visit(path.join(home, 'archived_sessions'), 0);
  if (found.length !== 1) throw new Error('Recipient rollout is absent or ambiguous');
  return found[0];
}

export async function observeRecipientRollout({ recipientThreadId, env, homeDir = os.homedir(), signal, deadline = Date.now() + 150 }) {
  const options = { signal, deadline };
  if (!UUID.test(recipientThreadId)) throw new Error('Invalid recipient');
  const home = codexHome({ env, homeDir });
  const filename = await findRollout(home, recipientThreadId, options);
  const opened = await openRollout(filename, recipientThreadId, options);
  try {
    const { stat, header, handle } = opened;
    const anchorOffset = Math.max(0, stat.size - 256);
    const anchor = await readAt(handle, anchorOffset, stat.size - anchorOffset);
    if (anchor.at(-1) !== 10) throw new Error('Incomplete baseline');
    stopped(options);
    return { filename, recipientThreadId, size: stat.size, dev: stat.dev, ino: stat.ino,
      birthtimeNs: stat.birthtimeNs, header, anchorOffset, anchor };
  } finally { await opened.handle.close(); }
}

function decodeInput(text) {
  // Native envelopes escape XML/HTML punctuation. Unknown named entities are
  // rejected instead of claiming a hash that differs from the native reader.
  return text.replace(/&(#x[0-9a-f]+|#\d+|[A-Za-z][A-Za-z0-9]*);?/gi, (whole, token) => {
    const known = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };
    if (Object.hasOwn(known, token) && whole.endsWith(';')) return known[token];
    if (!token.startsWith('#') || !whole.endsWith(';')) throw new Error('Unsupported native entity');
    const code = token[1].toLowerCase() === 'x' ? parseInt(token.slice(2), 16) : Number(token.slice(1));
    // Python html.unescape remaps C1 controls; reject those and invalid scalars.
    if (code <= 0 || code > 0x10ffff || (code < 32 && ![9, 10, 12, 13].includes(code)) ||
        (code >= 0x7f && code <= 0x9f) || (code >= 0xd800 && code <= 0xdfff) ||
        (code >= 0xfdd0 && code <= 0xfdef) || (code & 0xffff) >= 0xfffe) throw new Error('Invalid native entity');
    return String.fromCodePoint(code);
  });
}

function incoming(row) {
  const p = row.payload;
  const item = row.type === 'response_item' && p?.type === 'function_call_output' ? p
    : row.type === 'event_msg' && p?.type === 'item_completed' && p.item?.type === 'FunctionCallOutput' ? p.item : null;
  if (!item || !ID.test(item.id ?? '')) return null;
  const signature = JSON.stringify([item.name, item.namespace, item.output]);
  if (item.name !== 'send_message_to_thread' || item.namespace !== 'codex_app') return { id: item.id, signature };
  if (typeof item.output !== 'string') throw new Error('Malformed native incoming item');
  const match = /^\s*<codex_delegation>\s*<source_thread_id>([0-9a-f-]{36})<\/source_thread_id>\s*<input>([\s\S]*?)<\/input>\s*<\/codex_delegation>\s*$/.exec(item.output);
  if (!match || !UUID.test(match[1])) throw new Error('Malformed native incoming item');
  return { id: item.id, signature, carrier: match[1], text: strip(decodeInput(match[2])) };
}

export async function publishDeliveryProvenance({ baseline, bridgeMessageId, senderApp, senderId, transportThreadId,
  message, deliveredText = message, homeDir = os.homedir(), signal, deadline = Date.now() + 300 }) {
  const options = { signal, deadline };
  if (!baseline || !ID.test(bridgeMessageId) || !['claude', 'codex'].includes(senderApp) || !UUID.test(senderId) || !UUID.test(transportThreadId) || typeof message !== 'string' || typeof deliveredText !== 'string') throw new Error('Invalid verified delivery');
  const opened = await openRollout(baseline.filename, baseline.recipientThreadId, options);
  let match;
  try {
    const { handle, stat, header } = opened;
    if (stat.dev !== baseline.dev || stat.ino !== baseline.ino || stat.birthtimeNs !== baseline.birthtimeNs || stat.size < baseline.size || stat.size - baseline.size > TAIL_BYTES || !header.equals(baseline.header)) throw new Error('Rollout rotated or truncated');
    if (!(await readAt(handle, baseline.anchorOffset, baseline.anchor.length)).equals(baseline.anchor)) throw new Error('Baseline changed');
    const tail = await readAt(handle, baseline.size, stat.size - baseline.size);
    if (!tail.length || tail.at(-1) !== 10) throw pending('Incomplete appended tail');
    const items = new Map();
    for (const line of utf8(tail).split('\n').filter(Boolean)) {
      stopped(options);
      const item = incoming(strictJson(line));
      if (!item) continue;
      const prior = items.get(item.id);
      if (prior && prior.signature !== item.signature) throw new Error('Conflicting native mirrors');
      items.set(item.id, item);
    }
    const matches = [...items.values()].filter(item => item.text === strip(deliveredText) && item.carrier === transportThreadId);
    if (!matches.length) throw pending('Native item absent');
    if (matches.length !== 1) throw new Error('Native item ambiguous');
    match = matches[0];
    const after = await rolloutStat(handle);
    if (after.size < stat.size || (after.size === stat.size && after.mtimeNs !== stat.mtimeNs)) throw new Error('Rollout changed or truncated during read');
    if (after.size > stat.size) throw pending('Tail still changing');
  } finally { await opened.handle.close(); }
  const record = { schema_version: 1, issuer: 'bridge-claude-codex', issuer_version: ISSUER_VERSION,
    evidence: 'verified-delivery-and-native-item', bridge_message_id: bridgeMessageId,
    recipient_thread_id: baseline.recipientThreadId, native_message_id: match.id, transport_thread_id: match.carrier,
    native_text_sha256: digest(match.text), message_sha256: digest(message), sender_app: senderApp, sender_id: senderId, created_at: Date.now() };
  const bytes = Buffer.from(JSON.stringify(record) + '\n');
  if (bytes.length > 4096) throw new Error('Projection too large');
  const directory = path.join(homeDir, '.cockdex', 'bridge-provenance', 'v1', baseline.recipientThreadId, digest(match.id));
  await noLinks(directory, options, true);
  const target = path.join(directory, digest(bridgeMessageId) + '.json');
  const temporary = path.join(directory, `.pending-${crypto.randomUUID()}`);
  let tempCreated = false;
  try {
    stopped(options);
    const output = await fs.open(temporary, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW || 0), 0o600);
    tempCreated = true;
    try { await output.writeFile(bytes); await output.sync(); } finally { await output.close(); }
    await noLinks(directory, options);
    stopped(options);
    // link is atomic and refuses an existing destination; rename would overwrite.
    await fs.link(temporary, target);
    return record;
  } finally { if (tempCreated) await fs.unlink(temporary).catch(() => {}); }
}

async function bounded(operation, milliseconds, signal) {
  if (signal?.aborted) return null;
  const deadline = Date.now() + milliseconds;
  // Cooperative deadlines, not detached Promise.race work: no observer or writer
  // remains running after return. Each filesystem step checks the deadline.
  try { return await operation(deadline); } catch { return null; }
}

async function publishWhenSettled(options) {
  // Sequential observation only. Delayed rollout flushes and a concurrent append
  // can settle within this one post-send budget; a hard binding failure cannot.
  for (;;) {
    stopped(options);
    try { return await publishDeliveryProvenance(options); }
    catch (error) {
      if (error.code !== 'PROJECTION_PENDING') throw error;
      stopped(options);
      await delay(Math.min(15, Math.max(1, options.deadline - Date.now())), undefined,
        options.signal ? { signal: options.signal } : undefined);
    }
  }
}

// A failed send never reaches the publisher. Projection failure never changes
// successful transport results, retries transport, or escapes as a rejection.
export async function withDeliveryProvenance(options, send) {
  // Background events carry a receipt-bound peer envelope, not a chat identity.
  if (options.senderApp === 'service') return send();
  const baseline = await bounded(deadline => observeRecipientRollout({ ...options, deadline }), 150, options.signal);
  const result = await send();
  if (baseline && !options.signal?.aborted) await bounded(deadline => publishWhenSettled({ ...options, baseline, deadline }), 300, options.signal);
  return result;
}
