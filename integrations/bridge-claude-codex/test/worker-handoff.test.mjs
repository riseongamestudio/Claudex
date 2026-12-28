// All runtime/process/RPC dependencies are isolated; no live worker is touched.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { randomUUID } from 'node:crypto';
import { releaseWorker, adoptWorker, workerIndex, validateWorkerInput } from '../lib/worker-launch.mjs';
import { parseHandoffArgs, runWorkerHandoff } from '../scripts/worker-handoff.mjs';
import { COMMON_RUNTIME_FILES } from '../scripts/manifests.mjs';
import { executeWorkerEvent } from '../lib/bridge-service.mjs';

test('handoff preserves an existing long title without relaxing the new worker policy', async t => {
  const f = fixture(t);
  f.args.name = 'Review project updates and prepare a desktop package';
  assert.throws(() => validateWorkerInput({ ...f.args, model:'gpt-6.1-sol', message:'review' }), /2–6/);
  assert.equal((await f.release()).status, 'release-recorded');
  assert.equal((await f.adopt()).worker.name, f.args.name);
});

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-handoff-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const args = { thread_id: randomUUID(), operation_id: randomUUID(), owner_pid: 42,
    cwd: fs.realpathSync(root), name: 'Example Lead', model: 'gpt-6.3-astra', effort: 'high' };
  const ids = { thread_id: args.thread_id, operation_id: args.operation_id };
  const config = { env: { CODEX_HOME: path.join(root, 'codex') }, stateDir: path.join(root, 'framework') };
  const calls = [];
  const script = fileURLToPath(new URL('../../worker-host/worker_host.py', import.meta.url));
  const deps = { script, codex: process.execPath, python: process.execPath, probePython: async () => {}, probeDaemon: async () => {},
    command: async (exe, argv) => {
      calls.push({ exe, argv });
      const value = option => argv[argv.indexOf(option) + 1];
      if (argv[1] === 'release') {
        fs.writeFileSync(value('--ticket'), JSON.stringify({ v: 1, kind: 'runner-release', ...ids,
          cwd: args.cwd, name: args.name, model: args.model, effort: args.effort, codex_home: config.env.CODEX_HOME,
          owner: { pid: 42, start: 'old-server', runner_pid: 41, runner_start: 'old-runner' } }));
        return JSON.stringify({ status: 'release-recorded', ...ids });
      }
      if (argv[1] === 'verify') return JSON.stringify({ released: true, ...ids });
      if (argv[1] === 'launch') {
        const state = value('--state');
        fs.writeFileSync(path.join(state, 'ipc.key'), 'synthetic-fixture-only');
        fs.writeFileSync(path.join(state, 'lifecycle.json'), JSON.stringify({ status: 'adopted', ...ids, handoff_id: ids.operation_id }));
        return JSON.stringify({ pid: 99, status: 'spawned-not-ready' });
      }
      if (argv[1] === 'status') return JSON.stringify({ pid: 99, thread_id: ids.thread_id, name: args.name,
        model: args.model, effort: args.effort, status: 'idle' });
      throw new Error('Unexpected command');
    } };
  const context = { workerLaunch: deps };
  const release = patch => releaseWorker({ args, config, context, ...patch });
  const adopt = patch => adoptWorker({ args: ids, config, context, ...patch });
  return { root, args, ids, config, deps, calls, release, adopt,
    ticket: path.join(config.stateDir, 'worker-handoffs', ids.thread_id, ids.operation_id + '.json') };
}

test('runner release records exact existing configuration and never opens daemon or sends', async t => {
  const f = fixture(t);
  const answer = await f.release();
  assert.equal(answer.status, 'release-recorded'); assert.equal(answer.sent, false);
  const ticket = JSON.parse(fs.readFileSync(f.ticket));
  assert.equal(ticket.model, 'gpt-6.3-astra'); assert.equal(ticket.effort, 'high');
  assert.equal(f.calls.length, 1); assert.equal(f.calls[0].argv[1], 'release');
  assert.equal(workerIndex(f.config.stateDir, [f.ids.thread_id]).size, 0);
});

test('adoption registers the same UUID without sending, creating a thread or changing configuration', async t => {
  const f = fixture(t); await f.release();
  const answer = await f.adopt();
  assert.equal(answer.status, 'adopted'); assert.equal(answer.sent, false);
  assert.equal(answer.worker.thread_id, f.ids.thread_id);
  assert.equal(answer.worker.model, 'gpt-6.3-astra'); assert.equal(answer.worker.effort, 'high');
  assert.deepEqual(workerIndex(f.config.stateDir, [f.ids.thread_id]).get(f.ids.thread_id), answer.worker);
  const launch = f.calls.find(call => call.argv[1] === 'launch').argv;
  for (const [option, expected] of [['--thread-id', f.ids.thread_id], ['--model', 'gpt-6.3-astra'], ['--effort', 'high'], ['--handoff-file', f.ticket]])
    assert.equal(launch[launch.indexOf(option) + 1], expected);
  assert.ok(launch.includes('--claim-unowned'));
  assert.equal(f.calls.some(call => call.argv.includes('send') || call.argv.includes('turn/start') || call.argv.includes('thread/start')), false);
  const count = f.calls.length;
  assert.deepEqual(await f.adopt(), answer); assert.equal(f.calls.length, count);
  await assert.rejects(f.release(), { reason: 'target_busy' });
});

test('notLoaded without a runner ticket cannot trigger any probe or resume', async t => {
  const f = fixture(t);
  await assert.rejects(f.adopt(), { reason: 'route_unverified' });
  assert.equal(f.calls.length, 0);
});

test('old owner/runner still alive refuses before daemon probe or launch', async t => {
  const f = fixture(t); await f.release();
  const old = f.deps.command;
  f.deps.command = (exe, argv) => argv[1] === 'verify' ? JSON.stringify({ status: 'handoff-refused', error: 'Old runner is still alive' }) : old(exe, argv);
  f.deps.probeDaemon = () => { throw new Error('must not contact daemon'); };
  await assert.rejects(f.adopt(), { reason: 'route_unverified' });
  assert.equal(f.calls.some(call => call.argv[1] === 'launch'), false);
});

test('moved CODEX_HOME or a disabled daemon never adopts', async t => {
  const f = fixture(t); await f.release();
  const oldHome = f.config.env.CODEX_HOME;
  f.config.env.CODEX_HOME += '-different';
  await assert.rejects(f.adopt(), { reason: 'route_unverified' });
  f.config.env.CODEX_HOME = oldHome;
  f.config.env.CLAUDE_CODEX_BRIDGE_DAEMON = 'off';
  await assert.rejects(f.adopt(), { reason: 'access_denied' });
  assert.equal(f.calls.length, 1);
});

test('uncertain launch is inspect-only, never retried under the same or another operation', async t => {
  const f = fixture(t); await f.release();
  const old = f.deps.command;
  let launches = 0;
  f.deps.command = (exe, argv) => {
    if (argv[1] === 'launch') { launches++; throw new Error('synthetic lost creation reply'); }
    return old(exe, argv);
  };
  await assert.rejects(f.adopt(), error => error.deliveryUnknown === true);
  await assert.rejects(f.adopt(), error => error.deliveryUnknown === true);
  const anotherId = randomUUID(), anotherFile = path.join(path.dirname(f.ticket), anotherId + '.json');
  const ticket = JSON.parse(fs.readFileSync(f.ticket)); ticket.operation_id = anotherId;
  fs.writeFileSync(anotherFile, JSON.stringify(ticket));
  await assert.rejects(f.adopt({ args: { ...f.ids, operation_id: anotherId } }), error => error.deliveryUnknown === true);
  assert.equal(launches, 1);
});

test('changed release ticket or adopted lifecycle cannot produce a managed route', async t => {
  const f = fixture(t); await f.release(); await f.adopt();
  const ticket = JSON.parse(fs.readFileSync(f.ticket)); ticket.model = 'changed';
  fs.writeFileSync(f.ticket, JSON.stringify(ticket));
  assert.throws(() => workerIndex(f.config.stateDir, [f.ids.thread_id]), { reason: 'route_unverified' });
  await assert.rejects(f.adopt(), { reason: 'id_conflict' });
});

test('CLI rejects source/model overrides during adoption, reports a bounded receipt and dispatches once', async t => {
  const f = fixture(t);
  for (const argv of [['adopt', '--thread-id', f.ids.thread_id], ['adopt', '--thread-id', f.ids.thread_id, '--operation-id', f.ids.operation_id, '--model', 'changed'],
    ['release', '--thread-id', f.ids.thread_id, '--owner-pid', '42', '--operation-id', f.ids.operation_id]]) assert.throws(() => parseHandoffArgs(argv));
  let writes = '', errors = '', calls = 0;
  const code = await runWorkerHandoff({ argv: ['adopt', '--thread-id', f.ids.thread_id, '--operation-id', f.ids.operation_id],
    env: { CLAUDE_CODEX_BRIDGE_STATE_DIR: f.config.stateDir }, stdout: { write: text => { writes += text; } }, stderr: { write: text => { errors += text; } },
    execute: async input => { calls++; assert.deepEqual(input.args, f.ids); return { status: 'adopted', sent: false }; } });
  assert.equal(code, 0); assert.equal(calls, 1); assert.equal(JSON.parse(writes).status, 'adopted'); assert.equal(errors, '');
});

test('packaging includes the handoff CLI and process-proof helper', () => {
  assert.ok(COMMON_RUNTIME_FILES.includes('scripts/worker-handoff.mjs'));
  assert.ok(COMMON_RUNTIME_FILES.includes('worker-host/owner_handoff.py'));
});

test('an adopted registration accepts standard service events once through the fake daemon with no configuration override', async t => {
  const f = fixture(t); await f.release(); await f.adopt();
  const log = path.join(f.root, 'fake-rpc.jsonl'), scenario = path.join(f.root, 'scenario.json');
  fs.writeFileSync(log, '');
  fs.writeFileSync(scenario, JSON.stringify({ logFile: log,
    threads: [{ id: f.ids.thread_id, cwd: f.args.cwd, status: { type: 'idle' } }] }));
  const context = { ...f.config, daemon: { command: process.execPath,
    args: [fileURLToPath(new URL('./fixtures/fake-codex-proxy.mjs', import.meta.url)), scenario] } };
  const event = { thread_id: f.ids.thread_id, message_id: randomUUID(), message: 'Synthetic fixture completion.' };
  const result = await executeWorkerEvent(event, context);
  assert.equal(result.delivery.from.app, 'service'); assert.equal(result.delivery.from.id, 'claudex-events');
  assert.equal(result.delivery.to.id, f.ids.thread_id); assert.equal(result.delivery.status, 'submitted');
  await executeWorkerEvent(event, context);
  const requests = fs.readFileSync(log, 'utf8').trim().split('\n').map(JSON.parse);
  const turns = requests.filter(row => row.method === 'turn/start');
  assert.equal(turns.length, 1);
  assert.match(turns[0].params.input[0].text, /^\[Claudex peer service claudex-events /);
  assert.equal(Object.hasOwn(turns[0].params, 'model'), false);
  assert.equal(Object.hasOwn(turns[0].params, 'effort'), false);
  assert.equal(requests.some(row => ['thread/start', 'thread/resume'].includes(row.method)), false);
});
