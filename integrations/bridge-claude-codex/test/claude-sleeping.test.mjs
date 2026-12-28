import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { resolveOrWake, sleepingChats, desktopTitles } from '../lib/claude-desktop-chats.mjs';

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
