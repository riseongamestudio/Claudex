// Offline only: isolated registry/state, local test pipes and loopback receiver.
import assert from 'node:assert/strict';
import test from 'node:test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { PassThrough } from 'node:stream';
import { createHash, randomUUID } from 'node:crypto';
import { executeBridgeTool } from '../lib/bridge-service.mjs';
import { publicDelivery, NATIVE_WRITE_WARNING } from '../lib/delivery.mjs';
import { createClaudeModInbox, hasLiveClaudeModInbox } from '../lib/claude-mod-inbox.mjs';
import { resolveClaudeSession, sendToClaude } from '../lib/claude-sessions.mjs';
import { ledgerAt, readSession, finishMessage } from '../lib/store.mjs';
import { listReceived } from '../lib/received-messages.mjs';
import { OUTCOME_SCHEMA, outcome } from '../lib/outcome.mjs';
import { manualSend } from '../lib/manual-service.mjs';
import { runMcpServer } from '../scripts/mcp.mjs';

const supported = ['win32', 'darwin'].includes(process.platform);

async function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-confirmation-'));
  const registryDir = path.join(root, 'registry');
  fs.mkdirSync(registryDir);
  const stateDir = path.join(root, 'state');
  const caller = randomUUID(), recipient = randomUUID(), endpoints = [], writes = [];
  const context = { stateDir, registryDir, env: {},
    metadata: { 'x-codex-turn-metadata': { thread_id: caller } },
    processProbe: async () => ({ start: process.platform === 'win32' ? '1234567' : 'Mon Dec 28 12:00:00 2026' }) };
  const servers = [], inboxes = [];
  t.after(async () => {
    await Promise.all(inboxes.map(inbox => inbox.close()));
    await Promise.all(servers.map(server => new Promise(resolve => server.close(resolve))));
    fs.rmSync(root, { recursive: true, force: true });
  });
  async function endpoint(pid, updatedAt = 100, entrypoint = 'claude-desktop', status = 'idle') {
    const socketPath = process.platform === 'win32' ? `\\\\.\\pipe\\claudex-confirmation-${randomUUID()}` : path.join(root, `${pid}.sock`);
    const server = net.createServer(socket => {
      let body = '';
      socket.setEncoding('utf8');
      socket.on('error', () => {});
      socket.on('data', data => { body += data; });
      socket.on('end', () => { if (body) writes.push({ pid, body }); socket.end(); });
    });
    await new Promise(resolve => server.listen(socketPath, resolve));
    servers.push(server);
    const row = { pid, sessionId: recipient, entrypoint, status,
      messagingSocketPath: socketPath, procStart: (await context.processProbe()).start,
      pidDomain: process.platform === 'win32' ? `win32:${os.hostname().toLowerCase()}` : 'darwin', updatedAt };
    const token = 'a'.repeat(32);
    fs.writeFileSync(path.join(registryDir, `${pid}.json`), JSON.stringify(row));
    const hash = createHash('sha256').update(socketPath).digest('hex');
    fs.writeFileSync(path.join(registryDir, `${pid}.${hash}.key`), JSON.stringify({
      peerToken: token, procStart: row.procStart, pidDomain: row.pidDomain }));
    const resolved = { ...row, socketPath, token };
    endpoints.push(resolved);
    return resolved;
  }
  async function mod(endpoint) {
    const inbox = createClaudeModInbox(stateDir, endpoint);
    inboxes.push(inbox);
    await inbox.ready();
    return inbox;
  }
  const stored = id => Object.values(readSession(ledgerAt({ stateDir, threadId: caller })).messages).find(row => row.id === id);
  const assertWrites = async count => {
    // Windows pipe completion can precede the test server's next JS callback.
    for (let tries = 0; writes.length < count && tries < 100; tries++) await new Promise(resolve => setTimeout(resolve, 10));
    assert.equal(writes.length, count);
  };
  return { context, stateDir, registryDir, caller, recipient, endpoint, mod, writes, stored, assertWrites };
}

test('native Claude write is unconfirmed on send, replay, retry flag and both list directions', { skip: !supported }, async t => {
  const f = await fixture(t);
  await f.endpoint(process.pid, 100, 'cli');
  const args = { session_id: f.recipient, message: 'offline test payload', message_id: randomUUID() };
  const sent = await executeBridgeTool('send_to_claude', args, f.context);
  assert.equal(sent.delivery.status, 'uncertain');
  assert.equal(sent.delivery.confirmation, 'unconfirmed');
  assert.equal(sent.delivery.transport, 'claude_native');
  assert.equal(sent.summary, NATIVE_WRITE_WARNING);
  assert.equal(sent.outcome.delivered, 'unknown');
  assert.equal(sent.outcome.retry, 'no');
  assert.equal(sent.outcome.reason, 'native_write_unconfirmed');
  assert.equal(sent.outcome.record.message_id, args.message_id);
  assert.equal(f.stored(args.message_id).status, 'uncertain');
  for (const retry_failed of [false, true]) {
    const repeated = await executeBridgeTool('send_to_claude', { ...args, retry_failed }, f.context);
    assert.deepEqual(repeated, sent);
  }
  const listed = await executeBridgeTool('list_deliveries', { message_id: args.message_id }, f.context);
  assert.deepEqual(listed.deliveries[0], sent.delivery);
  const incoming = await listReceived(f.stateDir, { kind: 'claude', id: f.recipient }, { messageId: args.message_id });
  assert.deepEqual(incoming.deliveries[0], sent.delivery);
  await f.assertWrites(1);
});

test('legacy submitted native write is projected and replayed as unconfirmed without another write', { skip: !supported }, async t => {
  const f = await fixture(t);
  await f.endpoint(process.pid, 100, 'cli');
  const args = { session_id: f.recipient, message: 'legacy test payload', message_id: randomUUID() };
  await executeBridgeTool('send_to_claude', args, f.context);
  const original = f.stored(args.message_id);
  finishMessage(ledgerAt({ stateDir: f.stateDir, threadId: f.caller }), args.message_id,
    { status: 'submitted', route: original.route, receipt: { status: 'written', acknowledged: false } });
  const result = await executeBridgeTool('send_to_claude', args, f.context);
  assert.equal(result.delivery.confirmation, 'unconfirmed');
  assert.equal(result.delivery.status, 'uncertain');
  assert.equal(result.outcome.record.status, 'uncertain');
  assert.equal(result.outcome.retry, 'no');
  assert.equal(f.stored(args.message_id).status, 'submitted'); // No historical rewrite.
  await f.assertWrites(1);
});

test('authenticated mod queue admission remains valid and native socket is not written', { skip: !supported }, async t => {
  const f = await fixture(t);
  const endpoint = await f.endpoint(process.pid, 100, 'claude-desktop', 'busy');
  const inbox = await f.mod(endpoint);
  const args = { session_id: f.recipient, message: 'queue test payload', message_id: randomUUID() };
  const result = await executeBridgeTool('send_to_claude', args, f.context);
  assert.equal(result.delivery.status, 'submitted');
  assert.equal(result.delivery.accepted_into_queue, true);
  assert.equal(result.delivery.confirmation, undefined);
  assert.equal(result.outcome.delivered, true);
  assert.equal(f.stored(args.message_id).receipt.acknowledged, true);
  await executeBridgeTool('send_to_claude', args, f.context);
  const item = await inbox.take();
  assert.ok(item.text.includes(args.message));
  inbox.settle(item.id, true);
  assert.equal(inbox.hasPending(), false);
  assert.equal(f.writes.length, 0);
});

test('manual panel native write and its replay are unconfirmed without posting a success notice', { skip: !supported }, async t => {
  const f = await fixture(t);
  await f.endpoint(process.pid, 100, 'cli');
  const context = { ...f.context, env: { CODEX_APP_TOOLS_PIPE_PATH: process.platform === 'win32'
    ? `\\\\.\\pipe\\claudex-unused-offline-${randomUUID()}` : `/tmp/claudex-unused-offline-${randomUUID()}.sock` } };
  const args = { session_id: f.recipient, message: 'manual offline test', message_id: randomUUID() };
  const sent = await manualSend(args, context);
  assert.equal(sent.delivery.confirmation, 'unconfirmed');
  assert.equal(sent.delivery.status, 'uncertain');
  assert.equal(sent.outcome.reason, 'native_write_unconfirmed');
  assert.equal(sent.outcome.retry, 'no');
  const repeated = await manualSend({ ...args, retry_failed: true }, context);
  assert.equal(repeated.delivery.status, 'uncertain');
  assert.equal(repeated.outcome.reason, 'native_write_unconfirmed');
  assert.notEqual(repeated.notice_status, 'submitted');
  await f.assertWrites(1);
});

test('same UUID prefers authenticated live mod over a more recently used native-only window', { skip: !supported }, async t => {
  const f = await fixture(t);
  await f.endpoint(process.pid, 200);
  const older = await f.endpoint(process.ppid, 100);
  const inbox = await f.mod(older);
  assert.equal(await hasLiveClaudeModInbox({ stateDir: f.stateDir, endpoint: older }), true);
  assert.equal(await hasLiveClaudeModInbox({ stateDir: f.stateDir, endpoint: { ...older, token: 'b'.repeat(32) } }), false);
  assert.equal(inbox.hasPending(), false); // Readiness is read only.
  const found = await resolveClaudeSession(f.recipient, { registryDir: f.registryDir, stateDir: f.stateDir, probe: f.context.processProbe });
  assert.equal(found.pid, older.pid);
  await inbox.close();
  const fallback = await resolveClaudeSession(f.recipient, { registryDir: f.registryDir, stateDir: f.stateDir, probe: f.context.processProbe });
  assert.equal(fallback.pid, process.pid);
  assert.equal(f.writes.length, 0);
});

test('native-write outcome is in the closed schema; queue and other transports retain their meaning', () => {
  assert.ok(OUTCOME_SCHEMA.properties.reason.enum.includes('native_write_unconfirmed'));
  assert.deepEqual(outcome('native_write_unconfirmed'), { delivered: 'unknown', retry: 'no', reason: 'native_write_unconfirmed' });
  const base = { id: randomUUID(), route: { from: { kind: 'codex', id: randomUUID() }, to: { kind: 'codex', id: randomUUID() } },
    message: 'test', status: 'submitted', createdAt: 1, receipt: { status: 'written', acknowledged: false } };
  assert.equal(publicDelivery(base).status, 'submitted');
  assert.equal(publicDelivery({ ...base, receipt: { status: 'queued', method: 'queue' } }).read_when, 'next_turn');
  assert.equal(publicDelivery({ ...base, route: { ...base.route, to: { kind: 'claude', id: randomUUID() } },
    receipt: { status: 'written', method: 'claude_mod', acknowledged: true } }).confirmation, undefined);
});

test('MCP exposes confirmation and error outcomes to structured-only callers', async () => {
  const input = new PassThrough(), output = new PassThrough();
  const replies = new Map(); let partial = '', nextId = 0;
  output.on('data', chunk => {
    const lines = (partial + chunk.toString()).split('\n');
    partial = lines.pop();
    for (const line of lines) if (line) { const reply = JSON.parse(line); replies.get(reply.id)?.(reply); }
  });
  const server = runMcpServer({ input, output, env: {}, executor: (_, args) => {
    if (args.message === 'uncertain') throw Object.assign(new Error('Connection ended.'), { deliveryUnknown: true });
    throw Object.assign(new Error('Desktop inbox unavailable.'), { reason: 'target_unavailable' });
  } });
  const rpc = (method, params) => new Promise(resolve => {
    const id = ++nextId; replies.set(id, resolve);
    input.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
  try {
    await rpc('initialize', { protocolVersion: '2024-11-05', clientInfo: { name: 'offline-schema-test' } });
    input.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
    const catalog = (await rpc('tools/list', {})).result.tools;
    for (const [message, delivered, reason] of [['asleep', false, 'target_unavailable'], ['uncertain', 'unknown', 'delivery_unconfirmed']]) {
      const { result } = await rpc('tools/call', { name: 'send_to_claude',
        arguments: { session_id: randomUUID(), message, include_message: false } });
      assert.equal(result.isError, true);
      assert.equal(result.structuredContent.outcome.delivered, delivered);
      assert.equal(result.structuredContent.outcome.reason, reason);
      assert.equal(result.structuredContent.summary, result.content[0].text);
      assert.equal(result.structuredContent.delivery, undefined);
      assert.deepEqual(result.structuredContent.outcome, result._meta['bridge-claude-codex/outcome'].outcome);
      assert.deepEqual(result.structuredContent.outcome, JSON.parse(result.content[1].text).outcome);
    }
    for (const name of ['send_to_claude', 'panel_send', 'panel_retry_notice', 'list_deliveries', 'list_received']) {
      const tool = catalog.find(row => row.name === name);
      const properties = tool.outputSchema.properties;
      const projected = properties.delivery ?? properties.deliveries.items;
      assert.deepEqual(projected.properties.confirmation.enum, ['unconfirmed']);
      assert.deepEqual(projected.properties.transport.enum, ['claude_native']);
      assert.equal(projected.properties.warning.type, 'string');
      assert.ok(projected.properties.status.enum.includes('uncertain'));
      if (properties.outcome) assert.ok(properties.outcome.properties.reason.enum.includes('native_write_unconfirmed'));
    }
  } finally { input.end(); await server; }
});

test('Desktop with no receiver does not write into the unacknowledged native pipe', { skip: !supported }, async t => {
  const f = await fixture(t);
  await f.endpoint(process.pid);
  const endpoint = await resolveClaudeSession(f.recipient, { registryDir: f.registryDir, stateDir: f.stateDir, probe: f.context.processProbe });
  await assert.rejects(sendToClaude({ ...endpoint, stateDir: f.stateDir, message: 'offline', probe: f.context.processProbe, receiverWaitMs: 35 }),
    error => error.reason === 'target_unavailable' && !error.deliveryUnknown);
  await f.assertWrites(0);
});

for (const accepted of [true, false]) test('idle Desktop waits for delayed registration and prompt decision ' + accepted, { skip: !supported }, async t => {
  const f = await fixture(t);
  const endpoint = await f.endpoint(process.pid);
  const args = { session_id: f.recipient, message: 'delayed inbox', message_id: randomUUID() };
  let finished = false;
  const result = executeBridgeTool('send_to_claude', args, f.context).finally(() => { finished = true; });
  await new Promise(resolve => setTimeout(resolve, 120));
  const inbox = await f.mod(endpoint);
  const item = await inbox.take({});
  assert.ok(item?.text.includes(args.message));
  assert.equal(finished, false);
  assert.equal(inbox.settle(item.id, accepted), true);
  if (accepted) {
    const res = await result;
    assert.equal(res.delivery.status, 'submitted');
    assert.equal(res.delivery.accepted_into_queue, undefined);
    assert.equal(f.stored(args.message_id).receipt.acknowledged, true);
    await executeBridgeTool('send_to_claude', args, f.context);
  } else {
    await assert.rejects(result, e => e.reason === 'request_rejected' || e.outcome?.reason === 'request_rejected');
  }
  assert.equal(inbox.hasPending(), false);
  await f.assertWrites(0);
});
