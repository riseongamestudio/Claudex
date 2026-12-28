// Isolated receiver identities, loopback TLS and temporary storage only.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import https from 'node:https';
import { constants, randomBytes, randomUUID } from 'node:crypto';
import { claudeModReceiver } from '../lib/claude-mod-receiver.mjs';
import { createClaudeModInbox, retireEmptyInbox } from '../lib/claude-mod-inbox.mjs';
import { ledgerQuiescent, finishMessage, retainSettlement, repairSettlement } from '../lib/call-store.mjs';

function receiverFixture(t) {
  const endpoint = { sessionId: randomUUID(), pid: process.pid, procStart: 'fixture', pidDomain: 'fixture',
    entrypoint: 'claude-desktop', socketPath: 'fixture', token: randomBytes(16).toString('hex') };
  let take, incomplete = false, closed = 0;
  const inbox = { take: () => new Promise(resolve => { take = resolve; }), hasPending: () => false,
    quiesce: () => incomplete ? null : Promise.resolve(), close: async () => { closed++; },
    settle: () => true, renew() {}, release: () => true };
  const receiver = claudeModReceiver({ resolve: async () => endpoint, open: () => inbox,
    forward: () => { throw new Error('Quiescence must not hand off a message.'); } });
  t.after(() => receiver.close());
  const context = { metadata: { 'claudecode/toolUseId': 'toolu_plugin_fixture' }, callerSessionId: endpoint.sessionId };
  const instance = randomUUID();
  return { receiver, call: (action, fields = {}) => receiver.call({ action, session_id: endpoint.sessionId, instance, ...fields }, context),
    release: item => take(item), ready: () => typeof take === 'function', incomplete: value => { incomplete = value; }, closed: () => closed };
}
const tick = () => new Promise(resolve => setImmediate(resolve));

test('reload waits for the current take without cancelling it, then closes only an empty inbox', async t => {
  const f = receiverFixture(t);
  const poll = f.call('take'); await tick();
  assert.equal(f.ready(), true);
  assert.equal(await f.receiver.quiesce(), false);
  assert.equal(f.closed(), 0);
  f.release(null); await poll;
  assert.equal(await f.receiver.quiesce(), true);
  assert.equal(f.closed(), 1);
});

test('a claimed or declined delivery blocks reload until its real settlement', async t => {
  for (const accepted of [true, false]) {
    const f = receiverFixture(t);
    const poll = f.call('take'); await tick();
    f.release({ id: 'claim', text: 'private fixture', queued: true });
    assert.equal((await poll).id, 'claim');
    assert.equal(await f.receiver.quiesce(), false);
    await f.call('settle', { id: 'claim', accepted });
    assert.equal(await f.receiver.quiesce(), accepted);
    if (!accepted) {
      const next = f.call('take'); await tick();
      f.release(null); await next;
      assert.equal(await f.receiver.quiesce(), true);
    }
  }
});

test('an upload reserved after an empty poll refuses the intake fence', async t => {
  const f = receiverFixture(t);
  const poll = f.call('take'); await tick(); f.release(null); await poll;
  f.incomplete(true);
  assert.equal(await f.receiver.quiesce(), false);
  assert.equal(f.closed(), 0);
  f.incomplete(false);
  assert.equal(await f.receiver.quiesce(), true);
});

test('the actual inbox counts incomplete uploads and claimed messages before closing intake', { timeout: 10000 }, async t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'bridge-inbox-quiet-'));
  const endpoint = { sessionId: randomUUID(), pid: process.pid, procStart: 'fixture', pidDomain: 'fixture', token: randomBytes(16).toString('hex') };
  const inbox = createClaudeModInbox(path.join(root, 'state'), endpoint);
  let request;
  t.after(async () => { request?.destroy(); await inbox.close(); fs.rmSync(root, { recursive: true, force: true }); });
  await inbox.ready();
  const registration = JSON.parse(fs.readFileSync(path.join(root, 'state', 'claude-mod-inbox', `${process.pid}.json`), 'utf8'));
  let continued;
  const continuing = new Promise(resolve => { continued = resolve; });
  const completed = new Promise((resolve, reject) => {
    request = https.request({ host: '127.0.0.1', port: registration.port, method: 'POST', path: '/',
      minVersion: 'TLSv1.2', maxVersion: 'TLSv1.2', ciphers: 'PSK-AES128-GCM-SHA256', secureOptions: constants.SSL_OP_NO_TICKET,
      pskCallback: () => ({ identity: registration.generation, psk: Buffer.from(endpoint.token, 'hex') }), checkServerIdentity: () => undefined,
      headers: { 'X-Bridge-Window': registration.window, 'X-Bridge-Receipt': 'queued', 'Content-Length': 2, Expect: '100-continue' },
    }, response => { response.resume(); response.on('end', () => resolve(response.statusCode)); });
    request.once('error', reject); request.once('continue', continued); request.flushHeaders();
  });
  await continuing;
  const retire = () => retireEmptyInbox(path.join(root, 'state'), endpoint, registration.owner, registration.generation);
  request.write('a');
  await assert.rejects(retire(), {reason:'target_busy'});
  assert.equal(inbox.hasPending(), false); // No complete body, but capacity is reserved.
  assert.equal(inbox.quiesce(), null);
  request.end('b');
  assert.equal(await completed, 202);
  const claim = await inbox.take();
  assert.equal(claim.text, 'ab');
  await assert.rejects(retire(), {reason:'target_busy'});
  assert.equal(inbox.quiesce(), null);
  assert.equal(inbox.settle(claim.id, true), true);
  await assert.rejects(retireEmptyInbox(path.join(root, 'state'), endpoint, registration.owner, randomUUID()), {reason:'target_busy'});
  await retire();
  const closed = inbox.quiesce();
  assert.ok(closed instanceof Promise);
  await closed;
});

test('detached terminal writes and retained repairs prevent a runtime reload', async t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'bridge-ledger-quiet-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const session = { dir: root, stateFile: path.join(root, 'state.json'), threadId: randomUUID() };
  assert.equal(ledgerQuiescent(), true);
  const finishing = finishMessage(session, 'missing', { status: 'failed' });
  assert.equal(ledgerQuiescent(), false);
  await finishing.catch(() => {});
  assert.equal(ledgerQuiescent(), true);
  const record = { id: 'fixture', route: { app: 'fixture' }, attemptId: 'old', status: 'uncertain' };
  retainSettlement(session, record, { status: 'submitted' });
  assert.equal(ledgerQuiescent(), false);
  await repairSettlement(session, { ...record, attemptId: 'superseded', status: 'submitted' });
  assert.equal(ledgerQuiescent(), true);
});
