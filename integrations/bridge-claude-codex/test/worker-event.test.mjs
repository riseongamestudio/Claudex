// Inject dispatch; no live daemon, worker, plugin or message is used.
import test from 'node:test';
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { PassThrough, Readable } from 'node:stream';
import { MAX_EVENT_BYTES, readWorkerEventArgs, readWorkerEventText, runWorkerEvent,
  validateWorkerEvent } from '../lib/worker-event.mjs';

function fixture() {
  const thread_id = randomUUID(), message_id = randomUUID();
  const input = { thread_id, message_id, message: 'Có kết quả mới.\n' };
  const argv = ['--thread-id', thread_id, '--operation-id', message_id];
  const calls = [], output = [], errors = [];
  const execute = async value => {
    calls.push(value);
    return { delivery: { message_id, from: { app: 'service', id: 'claudex-events' },
      to: { app: 'codex', id: thread_id }, status: 'submitted', message: 'private body' },
    outcome: { delivered: true, retry: 'no', reason: 'submitted' }, private: 'private value' };
  };
  const run = override => runWorkerEvent({ argv, stdin: Readable.from([Buffer.from(input.message)]),
    stdout: { write: value => output.push(value) }, stderr: { write: value => errors.push(value) }, execute, ...override });
  return { input, argv, execute, calls, output, errors, run };
}

test('strict argument parser accepts only target and operation IDs', () => {
  const f = fixture();
  assert.deepEqual(readWorkerEventArgs(f.argv), { thread_id: f.input.thread_id, message_id: f.input.message_id });
  assert.deepEqual(readWorkerEventArgs(f.argv.map(value => value.startsWith('--') ? value : value.toUpperCase())),
    { thread_id: f.input.thread_id, message_id: f.input.message_id });
  for (const argv of [[], ['--thread-id'], ['--help', 'extra'], [...f.argv, '--sender', 'user'],
    [...f.argv, '--thread-id', randomUUID()], ['--thread-id', 'bad', '--operation-id', randomUUID()],
    [...f.argv, '--message', 'private'], [...f.argv, '--model', 'another']]) {
    assert.throws(() => readWorkerEventArgs(argv), { reason: 'invalid_argument' });
  }
});

test('validation preserves exact text and rejects injected identity or bad input', () => {
  const f = fixture();
  assert.deepEqual(validateWorkerEvent(f.input), f.input);
  for (const patch of [{ message: '' }, { message: '  \n' }, { message: 'bad\0' }, { message: '\ud800' },
    { message: 'a'.repeat(MAX_EVENT_BYTES + 1) }, { actor: 'user' }, { source: 'forged' },
    { thread_id: 'thread' }, { message_id: 'operation' }]) {
    assert.throws(() => validateWorkerEvent({ ...f.input, ...patch }), { reason: 'invalid_argument' });
  }
  assert.equal(validateWorkerEvent({ ...f.input, message: 'a'.repeat(MAX_EVENT_BYTES) }).message.length, MAX_EVENT_BYTES);
});

test('stdin is strict bounded UTF-8, including split characters and preserved BOM/newlines', async () => {
  const text = '\ufeffTiếng Việt\n', bytes = Buffer.from(text);
  assert.equal(await readWorkerEventText(Readable.from([bytes.subarray(0, 8), bytes.subarray(8)])), text);
  await assert.rejects(readWorkerEventText(Readable.from([Buffer.from([0xc3, 0x28])])), { reason: 'invalid_argument' });
  await assert.rejects(readWorkerEventText(Readable.from([Buffer.alloc(MAX_EVENT_BYTES + 1)])), { reason: 'invalid_argument' });
  const stalled = new PassThrough();
  await assert.rejects(readWorkerEventText(stalled, { timeoutMs: 10 }), { reason: 'invalid_argument' });
  assert.equal(stalled.destroyed, true);
});

test('one dispatch forwards only the validated fields and prints a body-free JSON receipt', async () => {
  const f = fixture();
  assert.equal(await f.run(), 0);
  assert.deepEqual(f.calls, [f.input]);
  const result = JSON.parse(f.output.join(''));
  assert.deepEqual(result, { ok: true, source: 'service:claudex-events', thread_id: f.input.thread_id,
    message_id: f.input.message_id, status: 'submitted', outcome: { delivered: true, retry: 'no', reason: 'submitted' } });
  assert.equal(f.errors.length, 0);
  assert(!f.output.join('').includes('private'));
  assert(!f.output.join('').includes(f.input.message));
});

test('invalid args, empty/malformed input and help never dispatch', async () => {
  for (const override of [{ argv: [] }, { stdin: Readable.from([]) },
    { stdin: Readable.from([Buffer.from([0xff])]) }, { argv: ['--help'] }]) {
    const f = fixture();
    const status = await f.run(override);
    assert.equal(status, override.argv?.[0] === '--help' ? 0 : 1);
    assert.equal(f.calls.length, 0);
  }
});

test('thrown private errors never escape or cause retries, and ambiguity is preserved', async () => {
  const f = fixture();
  let attempts = 0;
  assert.equal(await f.run({ execute: async () => { attempts++; throw new Error('secret token and task body'); } }), 1);
  assert.equal(attempts, 1);
  assert.deepEqual(JSON.parse(f.output.join('')).outcome,
    { delivered: 'unknown', retry: 'inspect', reason: 'delivery_unconfirmed' });
  assert(![...f.output, ...f.errors].join('').includes('secret'));
});

test('known core failures retain only closed outcome fields and matching record', async () => {
  const f = fixture();
  assert.equal(await f.run({ execute: async () => { throw Object.assign(new Error('private path'), {
    outcome: { delivered: false, retry: 'after_fix', reason: 'route_unavailable', private: 'secret',
      record: { message_id: f.input.message_id, status: 'failed', body: 'secret' } } }); } }), 1);
  assert.deepEqual(JSON.parse(f.output.join('')).outcome, { delivered: false, retry: 'after_fix', reason: 'route_unavailable',
    record: { message_id: f.input.message_id, status: 'failed' } });
  assert(![...f.output, ...f.errors].join('').includes('private'));
  assert(![...f.output, ...f.errors].join('').includes('secret'));
});

test('malformed/mismatched core receipts cannot claim delivery', async () => {
  for (const patch of [{ delivery: null }, { outcome: { delivered: true, retry: 'no', reason: 'private-value' } },
    { delivery: { message_id: randomUUID(), to: { app: 'codex', id: randomUUID() },
      from: { app: 'codex', id: randomUUID() }, status: 'submitted' } }]) {
    const f = fixture();
    assert.equal(await f.run({ execute: async input => ({ ...await f.execute(input), ...patch }) }), 1);
    assert.equal(JSON.parse(f.output.join('')).outcome.delivered, 'unknown');
    assert.equal(f.calls.length, 1);
    assert(!f.output.join('').includes('private-value'));
  }
});

test('an identical operation remains identical; adapter never assigns a new ID', async () => {
  const f = fixture();
  await f.run(); await f.run();
  assert.deepEqual(f.calls, [f.input, f.input]);
  // Framework dispatch, rather than this adapter, owns durable deduplication.
});

test('importing the CLI has no live dispatch side effect', async () => {
  await import('../scripts/worker-event.mjs');
});
