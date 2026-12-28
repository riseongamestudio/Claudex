import test from 'node:test';
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { parseReplacementArgs, runOwnerReplacement } from '../scripts/worker-replace-owner.mjs';

test('replacement CLI requires explicit maintenance intent and exact finite arguments', () => {
  const thread = randomUUID(), recovery = randomUUID();
  const argv = ['prepare', '--thread-id', thread, '--recovery-id', recovery, '--ticket', 'fixture.ticket',
    '--authorize-owner-replacement', 'yes'];
  assert.deepEqual(parseReplacementArgs(argv), { phase: 'prepare', args: {
    threadId: thread, recoveryId: recovery, ticketFile: 'fixture.ticket', authorize: true } });
  assert.deepEqual(parseReplacementArgs(['replace', '--thread-id', thread, '--ticket', 'fixture.ticket']),
    { phase: 'replace', args: { threadId: thread, ticketFile: 'fixture.ticket' } });
  for (const bad of [[], ['stop'], argv.slice(0, -2), [...argv, '--model', 'another'],
    [...argv, '--thread-id', thread], [...argv.slice(0, -1), 'no']]) assert.throws(() => parseReplacementArgs(bad));
});

test('replacement CLI exposes no send or stop and returns inspect-only on uncertain launch', async () => {
  let output = '', errors = '', calls = 0;
  const stdout = { write: value => { output += value; } }, stderr = { write: value => { errors += value; } };
  const argv = ['replace', '--thread-id', randomUUID(), '--ticket', 'fixture.ticket'];
  const exit = await runOwnerReplacement({ argv, env: {}, stdout, stderr, execute: async request => {
    calls++; assert.equal(Object.hasOwn(request, 'message'), false); assert.equal(Object.hasOwn(request, 'model'), false);
    throw Object.assign(new Error('lost launch receipt'), { reason: 'delivery_unconfirmed', deliveryUnknown: true });
  } });
  assert.equal(exit, 1); assert.equal(calls, 1);
  assert.deepEqual(JSON.parse(output), { status: 'owner-replacement-refused', reason: 'delivery_unconfirmed',
    sent: false, stopped: false, inspect_only: true });
  assert.match(errors, /lost launch receipt/);
});

test('replacement CLI prepare invokes maintenance handler once and does not dispatch other work', async () => {
  const thread = randomUUID(), recovery = randomUUID(); let output = '', calls = 0;
  const exit = await runOwnerReplacement({ env: {}, stdout: { write: value => { output += value; } }, stderr: { write() {} },
    argv: ['prepare', '--thread-id', thread, '--recovery-id', recovery, '--ticket', 'fixture.ticket',
      '--authorize-owner-replacement', 'yes'], execute: async request => {
      calls++; assert.equal(request.threadId, thread); assert.equal(request.authorize, true);
      return { status: 'replacement-prepared', sent: false, stopped: false };
    } });
  assert.equal(exit, 0); assert.equal(calls, 1); assert.equal(JSON.parse(output).stopped, false);
});
