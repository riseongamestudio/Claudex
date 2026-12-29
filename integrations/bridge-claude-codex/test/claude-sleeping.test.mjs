import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { resolveOrWake, sleepingChats, desktopTitles, desktopPeerRelay, reconcileClaudeReceipt } from '../lib/claude-desktop-chats.mjs';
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

test('paused Desktop uses only a reserved peer attempt and checks the exact authenticated receipt', async t => {
  const f = fixture(t);
  f.write('live');
  const home = f.opts.directories[0], state = path.join(home, '.local/share/claude-codex-bridge');
  const folder = path.join(home, '.claudex/claude-relay');
  fs.mkdirSync(folder, { recursive: true });
  const token = 'a'.repeat(64), epoch = 'b'.repeat(32);
  const calls = [];
  let disposition = 'received';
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
    if (req.url === '/claude/peer-ready') return res.end(JSON.stringify({ ready: true, epoch }));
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
