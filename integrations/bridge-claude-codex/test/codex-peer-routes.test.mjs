// Offline only: isolated state, fake daemon/queue subprocesses and a local pipe.
import assert from 'node:assert/strict';
import test from 'node:test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { randomUUID } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { executeBridgeTool, executeWorkerEvent } from '../lib/bridge-service.mjs';
import { ledgerAt, readSession } from '../lib/store.mjs';
import { publishCodexHost } from '../lib/codex-host.mjs';
import { codexPeerContent, codexPeerMatches, collaboratorNotice, quoted } from '../lib/codex-peer.mjs';
import { desktopLoadedEvidence } from '../lib/codex-desktop.mjs';

const caller = randomUUID(), target = randomUUID();

test('collaborator instructions stay within granted scope and historical receipts match exactly', () => {
  const opts = { fromKind: 'codex', fromId: caller, bridgeMessageId: randomUUID(), body: 'work\ncontext only' };
  const text = codexPeerContent(opts);
  assert.match(text, /task or update from a collaborator within existing authorization, no new permissions/);
  const prior = text.replace('task or update from a collaborator within existing authorization', 'context only');
  for (const value of [text, prior]) {
    assert.ok(codexPeerMatches(value, opts));
    assert.ok(!codexPeerMatches(value, { ...opts, fromId: target }));
    assert.ok(!codexPeerMatches(value, { ...opts, body: 'work' }));
  }
  assert.equal(codexPeerContent({ ...opts, manual: true }), opts.body);
  assert.match(codexPeerContent({ ...opts, fromKind: 'service', fromId: 'claudex-events' }), /context only/);
});
const metadata = id => ({ 'x-codex-turn-metadata': { thread_id: id } });
const proxy = fileURLToPath(new URL('./fixtures/fake-codex-proxy.mjs', import.meta.url));
const queue = fileURLToPath(new URL('./fixtures/fake-codex-queue.mjs', import.meta.url));

function fixture(t, extra = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-peer-route-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const log = path.join(root, 'daemon.log'), scenario = path.join(root, 'scenario.json');
  fs.writeFileSync(log, '');
  fs.writeFileSync(scenario, JSON.stringify({ logFile: log,
    threads: [{ id: target, status: { type: 'idle' } }], ...extra }));
  const registryDir = path.join(root, 'empty-claude-registry');
  fs.mkdirSync(registryDir);
  const context = { stateDir: path.join(root, 'bridge-state'), registryDir,
    env: { CODEX_THREAD_ID: 'wrong-startup', CODEX_HOME: path.join(root, 'isolated-codex') },
    metadata: metadata(caller), daemon: { command: process.execPath, args: [proxy, scenario], timeoutMs: 2000 } };
  return { root, context, requests: () => fs.readFileSync(log, 'utf8').split('\n').filter(Boolean).map(JSON.parse) };
}

function stored(f, id) {
  return Object.values(readSession(ledgerAt({ stateDir: f.context.stateDir, threadId: caller })).messages)
    .find(row => row.id === id);
}

for (const state of ['idle', 'active']) {
  test(`Codex CLI/agent -> loaded ${state} Codex uses runtime sender and daemon once`, async t => {
    const f = fixture(t, { threads: [{ id: target, status: { type: state } }] });
    const id = randomUUID(), body = 'A peer message, not a human instruction.';
    const args = { thread_id: target, message: body, message_id: id, sender_id: 'forged-argument' };
    const result = await executeBridgeTool('send_to_codex', args, f.context);
    assert.equal(result.delivery.from.app, 'codex');
    assert.equal(result.delivery.from.id, caller);
    assert.equal(result.delivery.to.id, target);
    assert.equal(result.delivery.status, 'submitted');
    const calls = f.requests().filter(row => row.method === 'turn/start');
    assert.equal(calls.length, 1);
    assert.equal(calls[0].params.clientUserMessageId, id);
    assert.equal(Object.hasOwn(calls[0].params, 'model'), false);
    assert.equal(Object.hasOwn(calls[0].params, 'effort'), false);
    assert.equal(calls[0].params.input[0].text, codexPeerContent({ fromKind: 'codex', fromId: caller,
      bridgeMessageId: id, body, remote: false }));
    assert.equal(stored(f, id).receipt.turn_id, state === 'active' ? 'turn-running' : 'turn-started');
    await executeBridgeTool('send_to_codex', args, f.context);
    assert.equal(f.requests().filter(row => row.method === 'turn/start').length, 1);
    const received = await executeBridgeTool('list_received', {}, { ...f.context, metadata: metadata(target) });
    assert.equal(received.deliveries[0].from.id, caller);
    assert.equal(received.deliveries[0].to.id, target);
  });
}

test('Codex Desktop -> loaded CLI auto selects daemon, never app-tools dispatch', async t => {
  const f = fixture(t);
  f.context.env.CODEX_APP_TOOLS_PIPE_PATH = `\\\\.\\pipe\\claudex-offline-unused-${randomUUID()}`;
  const result = await executeBridgeTool('send_to_codex', { thread_id: target, message: 'daemon target' }, f.context);
  assert.equal(result.delivery.status, 'submitted');
  assert.equal(f.requests().filter(row => row.method === 'turn/start').length, 1);
});

test('notLoaded auto refuses to invent ownership or send anything', async t => {
  const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
  await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'wait for owner' }, f.context),
    error => error.reason === 'target_unverified' && error.outcome.delivered === false);
  assert.equal(f.requests().filter(row => row.method === 'turn/start').length, 0);
});

test('missing or conflicting per-call source never borrows startup identity', async t => {
  const f = fixture(t);
  for (const meta of [{}, { ...metadata(caller), threadId: target }]) {
    await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'do not send' },
      { ...f.context, metadata: meta }));
  }
  assert.equal(f.requests().length, 0);
});

test('lost terminal reply stays uncertain and same ID never dispatches twice', async t => {
  const f = fixture(t, { dropAfter: 'turn/start' });
  const args = { thread_id: target, message: 'unknown delivery', message_id: randomUUID(), transport: 'terminal' };
  await assert.rejects(executeBridgeTool('send_to_codex', args, f.context),
    error => error.outcome.delivered === 'unknown');
  await assert.rejects(executeBridgeTool('send_to_codex', args, f.context),
    error => error.outcome.retry === 'inspect');
  assert.equal(f.requests().filter(row => row.method === 'turn/start').length, 1);
  assert.equal(stored(f, args.message_id).status, 'uncertain');
});

test('daemon access denial cannot fall through to queue or Desktop', async t => {
  const f = fixture(t, { errors: { 'thread/read': { code: -32001, message: 'Access denied' } } });
  await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'denied' }, f.context),
    error => error.reason === 'access_denied' && error.outcome.delivered === false);
  assert.equal(f.requests().filter(row => ['turn/start', 'thread/queue/add'].includes(row.method)).length, 0);
});

test('explicit unloaded CLI queues once with runtime metadata and receipt', async t => {
  const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
  const queueLog = path.join(f.root, 'queue.log'), scenario = path.join(f.root, 'queue.json');
  fs.writeFileSync(queueLog, '');
  fs.writeFileSync(scenario, JSON.stringify({ mode: 'ok', logFile: queueLog }));
  f.context.queue = { command: process.execPath, args: [queue, scenario] };
  const args = { thread_id: target, message: 'offline target', message_id: randomUUID(), transport: 'terminal' };
  const result = await executeBridgeTool('send_to_codex', args, f.context);
  assert.equal(result.delivery.read_when, 'next_turn');
  assert.equal(result.delivery.from.id, caller);
  assert.equal(stored(f, args.message_id).receipt.method, 'queue');
  await executeBridgeTool('send_to_codex', args, f.context);
  assert.equal(fs.readFileSync(queueLog, 'utf8').trim().split('\n').length, 1);
});

async function desktop(t, handler) {
  const pipe = process.platform === 'win32' ? `\\\\.\\pipe\\claudex-offline-${randomUUID()}`
    : path.join(os.tmpdir(), `claudex-${randomUUID()}.sock`);
  const calls = [];
  const server = net.createServer(socket => {
    let pending = Buffer.alloc(0);
    socket.on('error', () => {});
    socket.on('data', bytes => {
      pending = Buffer.concat([pending, bytes]);
      if (pending.length < 4 || pending.length < pending.readUInt32LE(0) + 4) return;
      const msg = JSON.parse(pending.subarray(4, 4 + pending.readUInt32LE(0)).toString('utf8'));
      calls.push(msg);
      const response = handler(msg);
      // A deliberately unanswered local read exercises the bounded discovery timeout.
      if (response === null) return;
      if (response === false) { socket.destroy(); return; }
      const body = Buffer.from(JSON.stringify({ jsonrpc: '2.0', id: msg.id, ...response }));
      const length = Buffer.alloc(4); length.writeUInt32LE(body.length);
      socket.end(Buffer.concat([length, body]));
    });
  });
  await new Promise((resolve, reject) => { server.once('error', reject); server.listen(pipe, resolve); });
  t.after(() => new Promise(resolve => server.close(resolve)));
  return { pipe, calls };
}
const tools = [{ name: 'list_threads', namespace: 'codex_app' }, { name: 'send_message_to_thread',
  namespace: 'codex_app', inputSchema: { properties: Object.fromEntries(['threadId', 'prompt', 'hostId']
    .map(name => [name, { type: 'string' }])) } }];

test('Desktop -> Desktop dispatch is native direct, without model/effort or another chat carrier', async t => {
  const f = fixture(t);
  const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : { result: { success: true, contentItems: [] } });
  f.context.env.CODEX_APP_TOOLS_PIPE_PATH = mock.pipe;
  const id = randomUUID(), body = 'native direct';
  const args = { thread_id: target, message: body, message_id: id, transport: 'desktop' };
  const result = await executeBridgeTool('send_to_codex', args, f.context);
  assert.equal(result.delivery.from.id, caller);
  assert.equal(f.requests().length, 0);
  const sent = mock.calls.find(row => row.method === 'tools/call');
  assert.equal(sent.params.tool, 'send_message_to_thread');
  assert.equal(sent.params.threadId, caller);
  assert.equal(sent.params.arguments.threadId, target);
  assert.equal(sent.params.arguments.hostId, 'local');
  assert.equal(sent.params.arguments.prompt, collaboratorNotice(`[From Codex Desktop session ${quoted(caller)}; bridge message ${quoted(id)}]`, body));
  assert.deepEqual(Object.keys(sent.params.arguments).sort(), ['hostId', 'prompt', 'threadId']);
});

test('uncertain Desktop native result never causes a second send or a daemon fallback', async t => {
  const f = fixture(t);
  const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : { result: { success: false, contentItems: [] } });
  f.context.env.CODEX_APP_TOOLS_PIPE_PATH = mock.pipe;
  const args = { thread_id: target, message: 'unknown native delivery', message_id: randomUUID(), transport: 'desktop' };
  await assert.rejects(executeBridgeTool('send_to_codex', args, f.context),
    error => error.outcome.delivered === 'unknown');
  await assert.rejects(executeBridgeTool('send_to_codex', args, f.context),
    error => error.outcome.retry === 'inspect');
  assert.equal(mock.calls.filter(row => row.params?.tool === 'send_message_to_thread').length, 1);
  assert.equal(f.requests().length, 0);
});

test('unknown Desktop discovery failure does not prescribe restart or dispatch', async t => {
  const f = fixture(t);
  const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : { error: { code: -32603, message: 'private-peer-error-do-not-expose' } });
  publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
  await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'no dispatch', transport: 'desktop' },
    f.context), error => {
      assert.equal(error.reason, 'internal_error');
      assert.equal(error.code, -32603);
      assert.match(error.message, /without a specific cause/);
      assert.match(error.message, /Diagnostic codes: -32603/);
      assert.doesNotMatch(error.message, /Restart Codex Desktop/);
      assert.doesNotMatch(error.message, /private-peer-error-do-not-expose/);
      return true;
    });
  assert.equal(mock.calls.some(row => row.params?.tool === 'send_message_to_thread'), false);
  assert.equal(mock.calls.filter(row => row.params?.tool === 'list_threads').length, 1);
});

test('closed Desktop discovery keeps its transport code without dispatching or assuming restart', async t => {
  const f = fixture(t);
  const mock = await desktop(t, () => false);
  publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
  await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'not dispatched', transport: 'desktop' }, f.context), error => {
    assert.equal(error.code, 'DESKTOP_CLOSED');
    assert.equal(error.reason, 'route_unavailable');
    assert.match(error.message, /Diagnostic codes: DESKTOP_CLOSED/);
    assert.doesNotMatch(error.message, /Restart Codex Desktop/);
    return true;
  });
  assert.equal(mock.calls.length, 1);
  assert.equal(mock.calls[0].method, 'tools/list');
  assert.equal(f.requests().length, 0);
});

test('read-only Desktop discovery retries a timed-out catalog and dispatches once after recovery', async t => {
  const f = fixture(t);
  let catalogs = 0;
  const mock = await desktop(t, msg => msg.method === 'tools/list'
    ? (++catalogs === 1 ? null : { result: { tools } })
    : msg.params.tool === 'list_threads' ? listing([{ id: target, kind: 'codex', hostId: 'local' }])
      : { result: { success: true, contentItems: [] } });
  publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
  f.context.desktop = { catalogMs: 100, listMs: 1000, budgetMs: 2000 };
  const result = await executeBridgeTool('send_to_codex', { thread_id: target, message: 'after read recovery', transport: 'desktop' }, f.context);
  assert.equal(result.delivery.status, 'submitted');
  assert.equal(catalogs, 2);
  assert.equal(mock.calls.filter(row => row.params?.tool === 'send_message_to_thread').length, 1);
  assert.equal(f.requests().length, 0);
});

test('exhausted Desktop discovery timeout is inconclusive and never sends or prescribes restart', async t => {
  const f = fixture(t);
  const mock = await desktop(t, () => null);
  publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
  f.context.desktop = { catalogMs: 100, listMs: 100, budgetMs: 1500 };
  await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'not dispatched', transport: 'desktop' }, f.context), error => {
    assert.equal(error.reason, 'route_unverified');
    assert.ok(['ATTEMPT_TIMEOUT', 'DESKTOP_TIMEOUT'].includes(error.code));
    assert.match(error.message, /did not answer in time/);
    assert.doesNotMatch(error.message, /Restart Codex Desktop|is running/);
    return true;
  });
  assert.equal(mock.calls.filter(row => row.method === 'tools/list').length, 3);
  assert.equal(mock.calls.some(row => row.method === 'tools/call'), false);
  assert.equal(f.requests().length, 0);
});

test('Desktop catalog membership, generic idle/active and source never establish loaded ownership', () => {
  for (const row of [{ status: 'idle', source: 'desktop' }, { status: 'active' }, { pinned: true },
    { status: { type: 'idle' } }, { loaded: 'true' }]) assert.equal(desktopLoadedEvidence(row), 'unknown');
  assert.equal(desktopLoadedEvidence({ loaded: true }), 'loaded');
  assert.equal(desktopLoadedEvidence({ isLoaded: true }), 'loaded');
  assert.equal(desktopLoadedEvidence({ loaded: true, status: { type: 'notLoaded' } }), 'notLoaded');
  assert.equal(desktopLoadedEvidence({ loaded: true, ownerClient: 'codex-cli' }), 'other-owner');
});

function listing(rows, pinnedThreads = []) {
  return { result: { success: true, contentItems: [{ type: 'inputText', text: JSON.stringify({ threads: rows, pinnedThreads }) }] } };
}

test('auto notLoaded consults Desktop and sends natively only with explicit loaded evidence', async t => {
  const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
  const desktopOwner = randomUUID();
  const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : msg.params.tool === 'list_threads' ? listing([{ id: target, kind: 'codex', status: 'idle', loaded: true, hostId: 'local' }])
      : { result: { success: true, contentItems: [] } });
  publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: desktopOwner });
  const result = await executeBridgeTool('send_to_codex', { thread_id: target, message: 'correct Desktop owner' }, f.context);
  assert.equal(result.delivery.status, 'submitted');
  const sent = mock.calls.find(row => row.params?.tool === 'send_message_to_thread');
  assert.equal(sent.params.threadId, desktopOwner);
  assert.equal(sent.params.arguments.threadId, target);
  assert.equal(sent.params.arguments.prompt, codexPeerContent({ fromKind: 'codex', fromId: caller,
    bridgeMessageId: result.delivery.message_id, body: 'correct Desktop owner', relayed: true }));
  assert.doesNotMatch(sent.params.arguments.prompt, new RegExp(desktopOwner));
  assert.equal(f.requests().some(row => ['thread/resume', 'turn/start', 'thread/queue/add'].includes(row.method)), false);
});

for (const row of [{ status: 'idle', source: 'desktop' }, { loaded: false },
  { loaded: true, ownerClient: 'codex-cli' }, { status: 'notLoaded', loaded: true }]) {
  test(`auto notLoaded refuses history/private-owner row ${JSON.stringify(row)}`, async t => {
    const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
    const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
      : listing([{ id: target, kind: 'codex', hostId: 'local', ...row }]));
    publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
    await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'owner unknown' }, f.context),
      error => error.reason === 'target_unverified' && /does not identify its owner/.test(error.message));
    assert.equal(mock.calls.some(call => call.params?.tool === 'send_message_to_thread'), false);
    assert.equal(f.requests().some(call => ['thread/resume', 'turn/start', 'thread/queue/add'].includes(call.method)), false);
  });
}

test('auto chooses the endpoint that asserts loaded, not an earlier matching historical row', async t => {
  const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
  const old = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : listing([{ id: target, kind: 'codex', status: 'idle' }]));
  const owner = randomUUID();
  const live = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : msg.params.tool === 'list_threads' ? listing([{ id: target, kind: 'codex', isLoaded: true }])
      : { result: { success: true, contentItems: [] } });
  publishCodexHost({ stateDir: f.context.stateDir, pipePath: live.pipe, threadId: owner });
  publishCodexHost({ stateDir: f.context.stateDir, pipePath: old.pipe, threadId: randomUUID() });
  await executeBridgeTool('send_to_codex', { thread_id: target, message: 'owner route' }, f.context);
  assert.equal(old.calls.some(row => row.params?.tool === 'send_message_to_thread'), false);
  assert.equal(live.calls.find(row => row.params?.tool === 'send_message_to_thread').params.threadId, owner);
});

test('auto rejects multiple Desktop owner claims instead of selecting the first', async t => {
  const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
  const mocks = [];
  for (let i = 0; i < 2; i++) {
    const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
      : listing([{ id: target, kind: 'codex', loaded: true }]));
    mocks.push(mock);
    publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
  }
  await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'ambiguous owner' }, f.context), { reason: 'route_unverified' });
  assert.equal(mocks.some(mock => mock.calls.some(row => row.params?.tool === 'send_message_to_thread')), false);
});

test('auto rechecks ownership instead of trusting cached context from an earlier send', async t => {
  const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
  let loaded = true;
  const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : msg.params.tool === 'list_threads' ? listing([{ id: target, kind: 'codex', loaded }])
      : { result: { success: true, contentItems: [] } });
  f.context.env.CODEX_APP_TOOLS_PIPE_PATH = mock.pipe;
  await executeBridgeTool('send_to_codex', { thread_id: target, message: 'first proof' }, f.context);
  loaded = false;
  await assert.rejects(executeBridgeTool('send_to_codex', { thread_id: target, message: 'second proof required' }, f.context), { reason: 'target_unverified' });
  assert.equal(mock.calls.filter(row => row.params?.tool === 'send_message_to_thread').length, 1);
});

test('loaded daemon owner takes precedence over a Desktop historical/global catalog', async t => {
  const f = fixture(t);
  const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : listing([{ id: target, kind: 'codex', loaded: true }]));
  f.context.env.CODEX_APP_TOOLS_PIPE_PATH = mock.pipe;
  await executeBridgeTool('send_to_codex', { thread_id: target, message: 'daemon owns it' }, f.context);
  assert.equal(mock.calls.length, 0);
  assert.equal(f.requests().filter(row => row.method === 'turn/start').length, 1);
});

test('auto native delivery uncertainty never re-enters discovery, daemon or queue', async t => {
  const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
  const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools } }
    : msg.params.tool === 'list_threads' ? listing([{ id: target, kind: 'codex', loaded: true }])
      : { result: { success: false, contentItems: [] } });
  publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
  const args = { thread_id: target, message: 'unknown once', message_id: randomUUID() };
  await assert.rejects(executeBridgeTool('send_to_codex', args, f.context), error => error.outcome.delivered === 'unknown');
  const count = mock.calls.length;
  await assert.rejects(executeBridgeTool('send_to_codex', args, f.context), error => error.outcome.retry === 'inspect');
  assert.equal(mock.calls.length, count);
  assert.equal(mock.calls.filter(row => row.params?.tool === 'send_message_to_thread').length, 1);
  assert.equal(f.requests().some(row => ['thread/resume', 'turn/start', 'thread/queue/add'].includes(row.method)), false);
});

for (const state of ['active', 'idle', 'systemError', 'notLoaded', 'unknown', 'different']) {
  test(`Desktop reads only exact target metadata before dispatch: ${state}`, async t => {
    const f = fixture(t, { threads: [{ id: target, status: { type: 'notLoaded' } }] });
    const catalog = [...tools, { name: 'read_thread', namespace: 'codex_app' }];
    const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools: catalog } }
      : msg.params.tool === 'read_thread' ? { result: { success: true, contentItems: [{ type: 'inputText',
        text: JSON.stringify({ thread: { id: state === 'different' ? randomUUID() : target,
          kind: 'codex', hostId: 'local', status: { type: state === 'different' ? 'idle' : state } } }) }] } }
      : { result: { success: true, contentItems: [] } });
    publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
    const attempt = executeBridgeTool('send_to_codex', { thread_id: target, message: 'owner test' }, f.context);
    const ok = ['active', 'idle', 'systemError'].includes(state);
    if (ok) await attempt; else await assert.rejects(attempt, { reason: 'target_unverified' });
    const read = mock.calls.find(r => r.params?.tool === 'read_thread');
    assert.deepEqual(read.params.arguments, { threadId: target, includeTurns: false });
    assert.equal(mock.calls.filter(r => r.params?.tool === 'send_message_to_thread').length, Number(ok));
    assert.equal(f.requests().some(r => ['thread/resume', 'turn/start', 'turn/steer'].includes(r.method)), false);
  });
}

for (const [state, origin, daemon, expected, overrides = {}] of [
  ['idle', 'Codex Desktop', 'notLoaded', true],
  ['systemError', 'Codex Desktop', 'notLoaded', true],
  ['systemError', 'Codex Desktop', 'notLoaded', false, { loaded: false }],
  ['systemError', 'Codex Desktop', 'notLoaded', false, { ownerClient: 'terminal' }],
  ['systemError', 'Codex Desktop', 'notLoaded', false, { hostId: 'remote' }],
  ['systemError', 'Codex Desktop', 'notLoaded', false, { id: randomUUID() }],
  ['notLoaded', 'Codex Desktop', 'notLoaded', true],
  ['notLoaded', 'Codex Desktop', 'active', false],
  ['notLoaded', 'codex_exec', 'notLoaded', false],
]) {
  test('service event through native Desktop only: ' + [state, origin, daemon, ...Object.keys(overrides)], async t => {
    const f = fixture(t, { threads: [{ id: target, status: { type: daemon } }] });
    const dir = path.join(f.context.env.CODEX_HOME, 'sessions');
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, 'rollout-test-' + target + '.jsonl'), JSON.stringify({
      type: 'session_meta', payload: { id: target, source: 'vscode', originator: origin },
    }) + '\n');
    const catalog = [...tools, { name: 'read_thread', namespace: 'codex_app' }];
    const mock = await desktop(t, msg => msg.method === 'tools/list' ? { result: { tools: catalog } }
      : msg.params.tool === 'read_thread' ? { result: { success: true, contentItems: [{ type: 'inputText',
        text: JSON.stringify({ thread: { id: target, kind: 'codex', hostId: 'local', status: { type: state }, ...overrides } }) }] } }
      : { result: { success: true, contentItems: [] } });
    publishCodexHost({ stateDir: f.context.stateDir, pipePath: mock.pipe, threadId: randomUUID() });
    const args = { thread_id: target, message_id: randomUUID(), message: 'fixture event' };
    const attempt = executeWorkerEvent(args, f.context);
    if (expected) {
      assert.equal((await attempt).outcome.delivered, true);
      await executeWorkerEvent(args, f.context);
    } else await assert.rejects(attempt, { reason: 'target_unverified' });
    const sends = mock.calls.filter(r => r.params?.tool === 'send_message_to_thread');
    assert.equal(sends.length, Number(expected));
    if (expected) assert.deepEqual(Object.keys(sends[0].params.arguments).sort(), ['hostId', 'prompt', 'threadId']);
    if (expected) assert.equal(sends[0].params.arguments.prompt, codexPeerContent({
      fromKind: 'service', fromId: 'claudex-events', bridgeMessageId: args.message_id, body: args.message }));
    assert.equal(f.requests().some(r => ['thread/resume', 'turn/start', 'turn/steer', 'thread/queue/add'].includes(r.method)), false);
  });
}
