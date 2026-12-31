import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { resolveOrWake, sleepingChats, desktopTitles, desktopPeerRelay, reconcileClaudeReceipt, standbyPeer, desktopCards } from '../lib/claude-desktop-chats.mjs';
import { createServer } from 'node:http';

function fixture(t) {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-sleeper-'));
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  const id = randomUUID(), local = 'local_' + randomUUID();
  let opens = 0;
  const write = (profile, extra = {}) => {
    const dir = path.join(base, profile, 'collection');
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, local + '.json'), JSON.stringify({
      recordKind: 'ccd', cliSessionId: id, sessionId: local,
      lastActivityAt: 100, title: 'Scratch', isArchived: false, ...extra }));
  };
  const opts = { directories: [base], open: async which => { assert.equal(which, local); ++opens; } };
  return { id, local, write, opts, count: () => opens };
}
const unavailable = async () => { throw Object.assign(Error('no inbox'), { reason: 'target_unavailable' }); };
const quickWake = (f, extra = {}) => ({ ...f.opts, turnMs: 0, settleMs: 1, pollMs: 1,
  relayPollMs: 1, wakeMs: 500, open: async () => {}, ...extra });

test('newest unarchived card wins despite identical activity timestamps; no duplicate for a live inbox', t => {
  const f = fixture(t);
  f.write('old', { isArchived: true, archiveSetAtMs: 101 });
  f.write('new', { title: 'New title', titleSetAtMs: 104, archiveSetAtMs: 103 });
  const rows = sleepingChats([], f.opts.directories);
  assert.equal(rows.length, 1);
  assert.equal(rows[0].title, 'New title');
  assert.equal(rows[0].status, 'sleeping');
  assert.equal(desktopTitles(new Set([f.id]), f.opts.directories).get(f.id), 'New title');
  assert.deepEqual(sleepingChats(rows, f.opts.directories), []);
});

test('never opens an archived, ambiguous, unknown or denied target', async t => {
  const f = fixture(t);
  f.write('old', { isArchived: true });
  await assert.rejects(resolveOrWake(f.id, unavailable, f.opts), { reason: 'target_unavailable' });
  f.write('mirror');
  await assert.rejects(resolveOrWake(f.id, unavailable, f.opts), { reason: 'target_unavailable' });
  await assert.rejects(resolveOrWake(randomUUID(), unavailable, f.opts), { reason: 'target_unavailable' });
  f.write('current', { lastActivityAt: 123 });
  await assert.rejects(resolveOrWake(f.id, async () => { throw Object.assign(Error(), { reason: 'access_denied' }); }, f.opts), { reason: 'access_denied' });
  assert.equal(f.count(), 0);
});

test('only verified Desktop identities may receive after a wake; simultaneous callers share an open', async t => {
  const f = fixture(t);
  f.write('one');
  const confirmed = { entrypoint: 'claude-desktop', sessionId: f.id };
  const check = endpoint => { let n = 0; return resolveOrWake(f.id, async () => n++ ? endpoint : unavailable(), f.opts); };
  assert.deepEqual(await Promise.all([check(confirmed), check(confirmed)]), [confirmed, confirmed]);
  assert.equal(f.count(), 1);
  await assert.rejects(check({ ...confirmed, entrypoint: 'cli' }), { reason: 'target_changed' });
  await assert.rejects(check({ ...confirmed, sessionId: randomUUID() }), { reason: 'target_changed' });
});

test('a deletion marker hides a cached Desktop card and forbids wake', async t => {
  const f = fixture(t);
  f.write('one');
  assert.equal(sleepingChats([], f.opts.directories).length, 1);
  fs.writeFileSync(path.join(f.opts.directories[0], 'one', 'collection', 'deleted_' + f.local.slice(6)), '');
  assert.deepEqual(sleepingChats([], f.opts.directories), []);
  await assert.rejects(resolveOrWake(f.id, unavailable, f.opts), { reason: 'target_unavailable' });
  assert.equal(f.count(), 0);
});

test('evicted, already selected Desktop chat is reselected once, even with two callers', async t => {
  const f = fixture(t);
  f.write('live');
  const opens = [];
  const opts = { ...f.opts, open: async local => opens.push(local), turnMs: 5, settleMs: 5, pollMs: 1, wakeMs: 1000 };
  const endpoint = { entrypoint: 'claude-desktop', sessionId: f.id };
  const resolve = async () => opens.length === 3 ? endpoint : unavailable();
  const send = () => resolveOrWake(f.id, resolve, opts);
  assert.deepEqual(await Promise.all([send(), send()]), [endpoint, endpoint]);
  assert.deepEqual(opens, [f.local, '', f.local]);
  assert.equal(await send(), endpoint);
  assert.equal(opens.length, 3);
});

test('never reopens an archived card, even if it changed during the list switch', async t => {
  const f = fixture(t);
  f.write('live');
  const opens = [];
  const opts = { ...f.opts, turnMs: 0, pollMs: 1, settleMs: 1, open: async local => {
    opens.push(local);
    if (!local) f.write('live', { isArchived: true, archiveSetAtMs: 200 });
  } };
  await assert.rejects(resolveOrWake(f.id, unavailable, opts), { reason: 'target_changed' });
  assert.deepEqual(opens, [f.local, '']);
});

test('a missing inbox has one bounded wake cycle, and cancellation stops the next one', async t => {
  const f = fixture(t);
  f.write('one');
  const opens = [];
  const opts = { ...f.opts, turnMs: 0, pollMs: 1, settleMs: 1, wakeMs: 200, open: async local => opens.push(local) };
  await assert.rejects(resolveOrWake(f.id, unavailable, opts), { reason: 'target_unavailable' });
  assert.deepEqual(opens, [f.local, '', f.local]);
  const stop = new AbortController();
  const open = async local => { opens.push(local); stop.abort(); };
  await assert.rejects(resolveOrWake(f.id, unavailable, { ...opts, open, signal: stop.signal }), { name: 'AbortError' });
  assert.deepEqual(opens, [f.local, '', f.local, f.local]);
});

test('a helper appearing after the first readiness probe is found without sending or opening again', async t => {
  const f = fixture(t);
  f.write('live');
  let probes = 0, writes = 0;
  const opens = [];
  const endpoint = await resolveOrWake(f.id, unavailable, quickWake(f, {
    open: async local => opens.push(local),
    peerRelay: async card => {
      assert.equal(card.id, f.id);
      assert.equal(card.local, f.local);
      if (++probes < 3) return;
      return async () => { writes++; return 'received'; };
    },
  }));
  assert.equal(probes, 3);
  assert.deepEqual(opens, [f.local, '', f.local]);
  assert.equal(writes, 0);
  assert.equal(await endpoint.peerRelay({}), 'received');
  assert.equal(writes, 1);
});

test('zero helpers remains a bounded unavailable result; repeated probes never dispatch', async t => {
  const f = fixture(t);
  f.write('live');
  let probes = 0;
  const opens = [];
  const started = performance.now();
  await assert.rejects(resolveOrWake(f.id, unavailable, quickWake(f, {
    wakeMs: 100, open: async local => opens.push(local), peerRelay: async () => { probes++; },
  })), { reason: 'target_unavailable' });
  assert.ok(probes > 1);
  assert.ok(performance.now() - started < 1000);
  assert.deepEqual(opens, [f.local, '', f.local]);
});

function spare(f, name = 'live', changes = {}) {
  const id = randomUUID(), local = 'local_' + randomUUID();
  const folder = path.join(f.opts.directories[0], name, 'collection');
  fs.mkdirSync(folder, { recursive: true });
  fs.writeFileSync(path.join(folder, local + '.json'), JSON.stringify({
    sessionId: local, cliSessionId: id, lastActivityAt: 120, title: 'Existing',
    recordKind: 'ccd', isArchived: false, ...changes,
  }));
  return { id, local };
}

test('pressure eviction and all inboxes asleep: warm one known plugin, restore target, deliver only after reservation', async t => {
  const f = fixture(t);
  f.write('live');
  const helper = spare(f), opened = [], deliveries = [];
  let ready = false, prepares = 0;
  const opts = quickWake(f, {
    rescueMs: 1, open: async local => {
      opened.push(local);
      if (local === helper.local) ready = true;
    },
    preparePeer: async () => { prepares++; return helper; },
    peerRelay: async card => ready ? async attempt => deliveries.push([card.id, attempt]) : undefined,
  });
  const [a, b] = await Promise.all([1, 2].map(() => resolveOrWake(f.id, unavailable, opts)));
  assert.equal(prepares, 1);
  assert.deepEqual(opened, [f.local, '', f.local, helper.local, f.local]);
  assert.deepEqual(deliveries, []);
  assert.equal(b.sessionId, f.id);
  await a.peerRelay('reserved');
  assert.deepEqual(deliveries, [[f.id, 'reserved']]);
});

test('standby never selects a different profile, a stale pin, self, an archived or unknown card', async t => {
  const f = fixture(t);
  f.write('live');
  const other = spare(f, 'another-account'), old = spare(f), archived = spare(f, 'live', { isArchived: true });
  for (const candidate of [other, { ...old, local: other.local }, f, archived, { id: randomUUID() }]) {
    const opened = [];
    await assert.rejects(resolveOrWake(f.id, unavailable, quickWake(f, {
      wakeMs: 65, rescueMs: 0, open: async local => opened.push(local),
      preparePeer: async () => candidate, peerRelay: async () => undefined,
    })), { reason: 'target_unavailable' });
    assert.deepEqual(opened, [f.local, '', f.local]);
  }
});

test('standby requires a live authenticated relay, exact profile and a previously registered identity', async t => {
  const f = fixture(t);
  const home = f.opts.directories[0], state = path.join(home, '.local/share/claude-codex-bridge');
  const root = path.join(home, 'claude-code-sessions'), account = randomUUID(), org = randomUUID();
  const dir = path.join(root, account, org), config = path.join(home, 'config.json');
  const write = (directory, id = randomUUID(), local = 'local_' + randomUUID()) => {
    fs.mkdirSync(directory, { recursive:true });
    fs.writeFileSync(path.join(directory, local + '.json'), JSON.stringify({
      sessionId: local, cliSessionId:id, recordKind:'ccd', isArchived:false, lastActivityAt:120,
    }));
    return { id, local };
  };
  write(dir, f.id, f.local);
  const spareCard = write(dir), foreign = write(path.join(root, randomUUID(), org));
  const card = desktopCards([root]).get(f.id);
  const folder = path.join(home, '.claudex/claude-relay');
  fs.mkdirSync(folder, { recursive: true });
  const epoch = 'b'.repeat(32), token = 'c'.repeat(64);
  let ready = false;
  const app = createServer(async (req, res) => {
    assert.equal(req.url, '/claude/peer-ready');
    assert.equal(req.headers.authorization, 'Bearer ' + token);
    let bytes = '';
    for await (const part of req) bytes += part;
    assert.deepEqual(JSON.parse(bytes), { target: f.id, local: f.local });
    res.end(JSON.stringify({ ready, epoch }));
  });
  await new Promise(resolve => app.listen(0, '127.0.0.1', resolve));
  t.after(() => app.close());
  fs.writeFileSync(path.join(folder, 'active.json'), JSON.stringify({
    schemaVersion: 1, token, epoch, url: 'http://127.0.0.1:' + app.address().port,
  }));
  const standby = () => standbyPeer(card, undefined, state, home, [root]);
  assert.equal(await standby(), undefined);
  fs.writeFileSync(path.join(folder, 'wake-peers.json'), JSON.stringify({
    schemaVersion: 1, peers: [foreign, { id: f.id, local: f.local }, spareCard],
  }));
  assert.equal(await standby(), undefined, 'no verified profile');
  const signIn = id => fs.writeFileSync(config, JSON.stringify({ lastKnownAccountUuid:id, lastActiveOrgUuid:org }));
  signIn(randomUUID());
  assert.equal(await standby(), undefined, 'inactive profile');
  signIn(account);
  assert.deepEqual(await standby(), spareCard);
  ready = true;
  assert.equal(await standby(), undefined);
});

test('a delayed helper cannot override an archived or reassigned card', async t => {
  for (const change of [{ isArchived: true, archiveSetAtMs: 200 }, { cliSessionId: randomUUID() }]) {
    const f = fixture(t);
    f.write('live');
    let writes = 0;
    await assert.rejects(resolveOrWake(f.id, unavailable, quickWake(f, { peerRelay: async () => {
      f.write('live', change);
      return async () => { writes++; };
    } })), { reason: 'target_changed' });
    assert.equal(writes, 0);
  }
});

test('a reserved peer route verifies the card again before dispatch', async t => {
  const f = fixture(t);
  f.write('live');
  let writes = 0;
  const endpoint = await resolveOrWake(f.id, unavailable, quickWake(f, {
    peerRelay: async () => async () => { writes++; },
  }));
  f.write('live', { isArchived: true, archiveSetAtMs: 200 });
  assert.throws(() => endpoint.peerRelay({}), { reason: 'target_changed' });
  assert.equal(writes, 0);
});

test('endpoint identity is checked again after unsuccessful readiness probes', async t => {
  const f = fixture(t);
  f.write('live');
  let probes = 0;
  await assert.rejects(resolveOrWake(f.id, async () => probes
    ? { sessionId: f.id, entrypoint: 'cli' } : unavailable(), quickWake(f, {
    peerRelay: async () => { probes++; },
  })), { reason: 'target_changed' });
  assert.equal(probes, 1);
});

test('cancellation ends a pending helper probe without accepting its late result', async t => {
  const f = fixture(t);
  f.write('live');
  const stop = new AbortController();
  let release, writes = 0;
  await assert.rejects(resolveOrWake(f.id, unavailable, quickWake(f, {
    signal: stop.signal, peerRelay: async () => {
      queueMicrotask(() => stop.abort());
      await new Promise(resolve => { release = resolve; });
      return async () => { writes++; };
    },
  })), { name: 'AbortError' });
  release();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(writes, 0);
});

test('a hung open or readiness inquiry cannot extend the wake budget', async t => {
  for (const hook of ['open', 'peerRelay', 'resolve']) {
    const f = fixture(t);
    f.write('live');
    const pending = () => new Promise(() => {});
    let reads = 0;
    const read = hook === 'resolve' ? async () => reads++ ? pending() : unavailable() : unavailable;
    const started = performance.now();
    await assert.rejects(resolveOrWake(f.id, read, quickWake(f, {
      wakeMs: 30, ...(hook === 'resolve' ? {} : { [hook]: pending }),
    })), { reason: 'target_unavailable' });
    assert.ok(performance.now() - started < 1000, hook);
  }
});

test('a cancelled waiter does not release a shared reselect still restoring the card', async t => {
  const f = fixture(t);
  f.write('live');
  const stop = new AbortController();
  const opens = [];
  let switched;
  const atList = new Promise(resolve => { switched = resolve; });
  const opts = quickWake(f, { settleMs: 30, open: async local => {
    opens.push(local);
    if (!local) switched();
  } });
  const endpoint = { entrypoint: 'claude-desktop', sessionId: f.id };
  const read = async () => opens.length === 3 ? endpoint : unavailable();
  const first = resolveOrWake(f.id, read, { ...opts, signal: stop.signal });
  const rejected = assert.rejects(first, { name: 'AbortError' });
  await atList;
  stop.abort();
  await rejected;
  assert.deepEqual(await resolveOrWake(f.id, read, opts), endpoint);
  assert.deepEqual(opens, [f.local, '', f.local]);
});

test('paused Desktop uses only a reserved peer attempt and checks the exact authenticated receipt', async t => {
  const f = fixture(t);
  f.write('live');
  const home = f.opts.directories[0], state = path.join(home, '.local/share/claude-codex-bridge');
  const folder = path.join(home, '.claudex/claude-relay');
  fs.mkdirSync(folder, { recursive: true });
  const token = 'a'.repeat(64), epoch = 'b'.repeat(32);
  const calls = [];
  let disposition = 'received', ready = true, onReady;
  const app = createServer(async (req, res) => {
    assert.equal(req.headers.authorization, 'Bearer ' + token);
    let bytes = '';
    for await (const part of req) bytes += part;
    const data = JSON.parse(bytes);
    if (req.url === '/claude/peer-receipt') {
      assert.deepEqual(Object.keys(data).sort(), ['message_id', 'sender', 'target']);
      return res.end(JSON.stringify({ received: disposition === 'received', epoch }));
    }
    assert.equal(data.local, f.local);
    assert.equal(data.target, f.id);
    if (req.url === '/claude/peer-ready') {
      onReady?.();
      return res.end(JSON.stringify({ ready, epoch }));
    }
    assert.equal(req.url, '/claude/peer-wake');
    assert.equal(data.message, undefined);
    calls.push(data);
    if (disposition === 'lost') return res.destroy();
    res.end(JSON.stringify({ status: disposition, epoch, attempt_id: disposition === 'other' ? 'another' : data.attempt_id }));
  });
  await new Promise(resolve => app.listen(0, '127.0.0.1', resolve));
  t.after(() => app.close());
  fs.writeFileSync(path.join(folder, 'active.json'), JSON.stringify({
    schemaVersion: 1, token, epoch, url: 'http://127.0.0.1:' + app.address().port }));
  const opts = { ...f.opts, turnMs: 0, pollMs: 1, peerRelay: card => desktopPeerRelay(card, undefined, state, home) };
  const endpoint = await resolveOrWake(f.id, unavailable, opts);
  assert.equal(f.count(), 1);
  assert.equal(calls.length, 0);
  const attempt = () => endpoint.peerRelay({ sender: randomUUID(), attemptId: randomUUID(), messageId: randomUUID() });
  ready = false;
  await assert.rejects(attempt(), { reason: 'target_unavailable' });
  assert.equal(calls.length, 0);
  ready = true;
  const active = path.join(folder, 'active.json');
  const original = fs.readFileSync(active, 'utf8');
  fs.writeFileSync(active, JSON.stringify({ schemaVersion: 1, token, epoch: 'c'.repeat(32),
    url: 'http://127.0.0.1:' + app.address().port }));
  await assert.rejects(attempt(), { reason: 'target_changed' });
  assert.equal(calls.length, 0);
  fs.writeFileSync(active, original);
  onReady = () => f.write('live', { isArchived: true, archiveSetAtMs: 200 });
  await assert.rejects(attempt(), { reason: 'target_changed' });
  assert.equal(calls.length, 0);
  onReady = undefined;
  f.write('live');
  onReady = () => fs.writeFileSync(active, JSON.stringify({ schemaVersion: 1, token, epoch: 'c'.repeat(32),
    url: 'http://127.0.0.1:' + app.address().port }));
  await assert.rejects(attempt(), { reason: 'target_changed' });
  assert.equal(calls.length, 0);
  onReady = undefined;
  fs.writeFileSync(active, original);
  assert.equal((await attempt()).acknowledged, true);
  disposition = 'not_sent';
  await assert.rejects(attempt(), { reason: 'target_unavailable' });
  for (disposition of ['other', 'lost', 'unknown']) {
    await assert.rejects(attempt(), { reason: 'delivery_unconfirmed', deliveryUnknown: true });
  }
  assert.equal(calls.length, 5);
  const record = { id: randomUUID(), direction: 'to_claude', status: 'uncertain', error: 'timeout',
    route: { from: {kind:'codex', id:randomUUID()}, to: {kind:'claude', id:f.id} } };
  const check = row => reconcileClaudeReceipt(row, undefined, state, home);
  assert.equal(await check(record), record);
  disposition = 'received';
  const observed = await check(record);
  assert.equal(observed.status, 'submitted');
  assert.equal(observed.receipt.observed, true);
  assert.equal(observed.error, undefined);
  assert.equal(record.status, 'uncertain');
  const queued = await check({ ...record, status: 'submitted', receipt: {method:'claude_mod', status:'queued'} });
  assert.equal(queued.receipt.status, 'written');
  assert.equal((await check({ ...record, status: 'failed' })).status, 'failed');
  assert.equal((await check({ ...record, manual: true })).status, 'uncertain');
  assert.equal(calls.length, 5);
  assert.equal(new Set(calls.map(c => c.attempt_id)).size, 5);
  assert.equal(await desktopPeerRelay({ id: f.id, local: f.local }, undefined, home, home), undefined);
});
