// Isolated host IPC/RPC fixtures only. Never starts a daemon, worker or service.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { executeBridgeTool, executeWorkerEvent } from '../lib/bridge-service.mjs';
import { releaseWorker, adoptWorker, workerIndex, privateConnection, privateWorkerStatus, ensurePrivateOwner } from '../lib/worker-launch.mjs';

const CAP = 24 * 1024 ** 3;
const metadata = thread => ({ 'x-codex-turn-metadata': { thread_id: thread } });

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-private-owner-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const actor = randomUUID(), target = randomUUID(), pid = 7123;
  const calls = [], rpc = [];
  const args = { operation_id: randomUUID(), name: 'Kiểm route private', cwd: fs.realpathSync(root),
    model: 'gpt-6.1-sol', effort: 'high', message: 'Only this bounded fixture task.' };
  const runtime = { pid, hostStatus: 'idle', model: args.model, turns: [], nativeError: null,
    badPid: false, badThread: false, badGuard: false, lostWrite: false, ambiguous: false };
  const script = fileURLToPath(new URL('../../worker-host/worker_host.py', import.meta.url));
  const deps = { capped: true, script, python: process.execPath, codex: process.execPath,
    probePython: async () => {}, probeDaemon: async () => { throw new Error('Private route must not probe a daemon'); },
    command: async (file, argv, options = {}) => {
      calls.push({ file, argv, options });
      const value = key => argv[argv.indexOf(key) + 1];
      if (argv.includes('release')) {
        const ticket = value('--ticket');
        fs.writeFileSync(ticket, JSON.stringify({ v: 1, kind: 'runner-release', operation_id: value('--operation-id'),
          thread_id: target, cwd: args.cwd, name: args.name, model: runtime.model, effort: args.effort,
          codex_home: path.join(root, 'codex'), owner: { pid: 42, start: 'old', runner_pid: 41, runner_start: 'old-runner' } }));
        return JSON.stringify({ status: 'release-recorded', thread_id: target, operation_id: value('--operation-id') });
      }
      if (argv.includes('verify')) {
        const ticket = JSON.parse(fs.readFileSync(value('--ticket')));
        return JSON.stringify({ released: true, thread_id: target, operation_id: ticket.operation_id });
      }
      if (argv.includes('launch')) {
        assert.equal(value('--process-memory-bytes'), String(CAP));
        const state = value('--state');
        fs.writeFileSync(path.join(state, 'ipc.key'), 'offline-fixture-not-a-real-key');
        const ticket = argv.includes('--handoff-file') ? JSON.parse(fs.readFileSync(value('--handoff-file'))) : null;
        fs.writeFileSync(path.join(state, 'lifecycle.json'), JSON.stringify({ status: ticket ? 'adopted' : 'created',
          thread_id: target, ...(ticket ? { handoff_id: ticket.operation_id } : {}) }));
        return JSON.stringify({ pid, status: 'spawned-not-ready' });
      }
      if (argv.includes('status')) return JSON.stringify({ pid: runtime.badPid ? runtime.pid + 1 : runtime.pid,
        thread_id: target, name: args.name, model: runtime.model, effort: args.effort,
        status: runtime.hostStatus, execution_route: 'private', ...(runtime.recovery ? { recovery: runtime.recovery } : {}),
        execution_guard: { process_memory_bytes: runtime.badGuard ? null : CAP,
          process_memory_limit: 'windows-private-job-per-process-commit' } });
      if (argv.includes('rpc')) {
        const request = JSON.parse(options.input); rpc.push(request);
        assert.equal(request.params.threadId, target);
        if (request.method === 'thread/read') return JSON.stringify({ result: { thread: {
          id: runtime.badThread ? actor : target, status: { type: runtime.hostStatus === 'active' ? 'active' : 'idle' },
          ...(request.params.includeTurns ? { turns: runtime.turns } : {}) } } });
        if (runtime.ambiguous) return JSON.stringify({ result: { turn: { id: 'ambiguous' } }, error: { code: -1, message: 'no' } });
        if (request.method === 'turn/start') {
          if (runtime.lostWrite) throw new Error('synthetic lost ACK after dispatch');
          if (runtime.nativeError) return JSON.stringify({ error: runtime.nativeError });
          const turn = { id: 'turn-' + request.params.clientUserMessageId, status: 'completed', items: [
            { type: 'userMessage', clientUserMessageId: request.params.clientUserMessageId, content: request.params.input },
            { type: 'agentMessage', phase: 'final_answer', text: 'EXACT_PRIVATE_RESULT' }] };
          runtime.turns.push(turn);
          return JSON.stringify({ result: { turn: { id: turn.id, status: 'inProgress' } } });
        }
        if (request.method === 'thread/queue/add') return JSON.stringify({ result: { queuedSubmission: {
          id: 'private-queue', clientUserMessageId: request.params.clientUserMessageId, input: request.params.input } } });
      }
      throw new Error('Unexpected runtime command: no live fallback is permitted');
    } };
  const env = { CLAUDE_CODEX_BRIDGE_DAEMON: 'off', CODEX_HOME: path.join(root, 'codex') };
  const stateDir = path.join(root, 'framework');
  const context = { env, stateDir, registryDir: path.join(root, 'empty-registry'), metadata: metadata(actor), workerLaunch: deps,
    daemon: { command: path.join(root, 'MUST_NOT_RUN_DAEMON.exe'), timeoutMs: 10 } };
  const config = { env, stateDir, workerRuntime: deps };
  return { root, args, actor, target, pid, runtime, deps, context, config, calls, rpc,
    launch: () => executeBridgeTool('start_worker', args, context),
    send: (patch = {}) => executeBridgeTool('send_to_codex', { thread_id: target, message: 'One peer message.', message_id: randomUUID(), ...patch }, context) };
}

test('capped launch first task and later sends use the exact private owner with daemon disabled', async t => {
  const f = fixture(t);
  const launched = await f.launch();
  assert.equal(launched.worker.thread_id, f.target);
  assert.equal(launched.delivery.from.id, f.actor);
  assert.equal(launched.delivery.status, 'submitted');
  const owner = workerIndex(f.config.stateDir, [f.target]).get(f.target);
  assert.equal(owner.privateOwner, true);
  const sent = await f.send();
  assert.equal(sent.delivery.to.id, f.target);
  assert.equal(f.rpc.filter(row => row.method === 'turn/start').length, 2);
  assert.equal(f.calls.some(call => call.argv.includes('daemon') || call.argv.includes('proxy')), false);
  assert.deepEqual(await f.launch(), launched);
  assert.equal(f.calls.filter(call => call.argv.includes('launch')).length, 1);
  await assert.rejects(f.send({ transport: 'desktop' }), { reason: 'invalid_argument' });
});

test('capped handoff keeps UUID/Astra and is reachable without starting or reading a daemon', async t => {
  const f = fixture(t); f.runtime.model = 'gpt-6.3-astra';
  const ids = { thread_id: f.target, operation_id: randomUUID() };
  await releaseWorker({ args: { ...ids, owner_pid: 42, cwd: f.args.cwd, name: f.args.name, model: f.runtime.model, effort: 'high' },
    config: f.config, context: { workerLaunch: f.deps } });
  const adopted = await adoptWorker({ args: ids, config: f.config, context: { workerLaunch: f.deps } });
  assert.equal(adopted.worker.thread_id, f.target);
  assert.equal(adopted.worker.model, 'gpt-6.3-astra');
  assert.equal(adopted.sent, false);
  assert.equal(f.rpc.length, 0);
  assert.equal(workerIndex(f.config.stateDir, [f.target]).get(f.target).privateOwner, true);
  const event = await executeWorkerEvent({ thread_id: f.target, message_id: randomUUID(), message: 'Synthetic service completion.' }, f.context);
  assert.equal(event.delivery.from.app, 'service');
  assert.equal(event.delivery.to.id, f.target);
  assert.equal(f.rpc.filter(row => row.method === 'turn/start').length, 1);
  assert.equal(f.calls.some(call => call.argv.includes('daemon')), false);
});

test('private replies come from the owner and exact task, with no unrelated final answer', async t => {
  const f = fixture(t); await f.launch();
  f.runtime.turns.unshift({ id: 'unrelated', status: 'completed', items: [
    { type: 'agentMessage', phase: 'final_answer', text: 'PRIVATE_UNRELATED_FINAL' }] });
  const reply = await executeBridgeTool('read_worker_reply', { message_id: f.args.operation_id }, f.context);
  assert.equal(reply.status, 'completed');
  assert.equal(reply.reply, 'EXACT_PRIVATE_RESULT');
  assert.equal(JSON.stringify(reply).includes('PRIVATE_UNRELATED_FINAL'), false);
  await assert.rejects(executeBridgeTool('read_worker_reply', { message_id: f.args.operation_id },
    { ...f.context, metadata: metadata(randomUUID()) }), { reason: 'target_unverified' });
  f.runtime.badThread = true;
  await assert.rejects(executeBridgeTool('read_worker_reply', { message_id: f.args.operation_id }, f.context), { reason: 'target_changed' });
});

test('private listing includes a worker absent from Desktop/daemon and uses owner live status', async t => {
  const f = fixture(t); await f.launch();
  f.runtime.hostStatus = 'active';
  const list = await executeBridgeTool('list_codex_threads', {}, f.context);
  const row = list.threads.find(row => row.thread_id === f.target);
  assert.equal(row.title, f.args.name);
  assert.equal(row.status, 'active');
  assert.equal(row.source, 'terminal');
  f.runtime.badPid = true;
  const stale = await executeBridgeTool('list_codex_threads', {}, f.context);
  assert.equal(stale.threads.find(row => row.thread_id === f.target).status, 'unknown');
  assert.ok(stale.issues.some(row => row.reason === 'target_changed'));
});

test('a daemon history row cannot override private live status or receive targeted reads', async t => {
  const f = fixture(t); await f.launch();
  delete f.context.env.CLAUDE_CODEX_BRIDGE_DAEMON;
  f.runtime.hostStatus = 'active';
  const log = path.join(f.root, 'daemon-catalog.jsonl'), scenario = path.join(f.root, 'daemon-scenario.json');
  fs.writeFileSync(log, '');
  fs.writeFileSync(scenario, JSON.stringify({ logFile: log, threads: [{ id: f.target, status: { type: 'notLoaded' }, name: 'Saved title' }] }));
  f.context.daemon = { command: process.execPath,
    args: [fileURLToPath(new URL('./fixtures/fake-codex-proxy.mjs', import.meta.url)), scenario] };
  const list = await executeBridgeTool('list_codex_threads', {}, f.context);
  assert.equal(list.threads.find(row => row.thread_id === f.target).status, 'active');
  await f.send();
  const methods = fs.readFileSync(log, 'utf8').trim().split('\n').map(JSON.parse).map(row => row.method);
  assert.ok(methods.includes('thread/list'));
  assert.equal(methods.some(method => ['thread/read', 'thread/resume', 'turn/start'].includes(method)), false);
});

test('private identity/cap mismatch blocks before any write and never tries another owner', async t => {
  for (const bad of ['badPid', 'badGuard']) {
    const f = fixture(t); await f.launch();
    const before = f.rpc.filter(row => row.method === 'turn/start').length;
    f.runtime[bad] = true;
    await assert.rejects(f.send(), { reason: 'target_changed' });
    assert.equal(f.rpc.filter(row => row.method === 'turn/start').length, before);
  }
});

test('private write with lost receipt stays uncertain and the same operation is never sent twice', async t => {
  const f = fixture(t); await f.launch(); f.runtime.lostWrite = true;
  const args = { message: 'Unconfirmed private input.', message_id: randomUUID() };
  await assert.rejects(f.send(args), error => error.outcome.delivered === 'unknown');
  await assert.rejects(f.send(args), error => error.outcome.retry === 'inspect');
  assert.equal(f.rpc.filter(row => row.method === 'turn/start').length, 2);
});

test('only exact native NotSubmitted allows a private queue fallback', async t => {
  const f = fixture(t); await f.launch();
  f.runtime.nativeError = { code: -32603, message: 'failed to submit turn input: ActiveTurnNotSteerable { turn_kind: Compact }', data: null };
  const sent = await f.send();
  assert.equal(sent.delivery.status, 'submitted');
  assert.equal(f.rpc.filter(row => row.method === 'thread/queue/add').length, 1);
  const write = f.rpc.findLast(row => row.method === 'turn/start');
  const queued = f.rpc.findLast(row => row.method === 'thread/queue/add');
  assert.deepEqual(queued.params, write.params);
});

test('private malformed replies and wrong targets fail closed without daemon fallback', async t => {
  const f = fixture(t); await f.launch();
  const owner = workerIndex(f.config.stateDir, [f.target]).get(f.target);
  const connection = privateConnection(owner, f.config);
  const before = f.calls.length;
  await assert.rejects(connection.request('thread/read', { threadId: f.actor }), { reason: 'target_unverified' });
  assert.equal(f.calls.length, before);
  f.runtime.ambiguous = true;
  await assert.rejects(connection.request('turn/start', { threadId: f.target, input: [{ type: 'text', text: 'fixture' }],
    clientUserMessageId: randomUUID() }), error => error.deliveryUnknown === true);
  f.runtime.hostStatus = 'disconnected';
  await assert.rejects(connection.request('thread/read', { threadId: f.target }), { reason: 'target_unavailable' });
});

test('private status API verifies the owner rather than trusting a saved idle status', async t => {
  const f = fixture(t); await f.launch();
  const owner = workerIndex(f.config.stateDir, [f.target]).get(f.target);
  f.runtime.hostStatus = 'active';
  assert.equal((await privateWorkerStatus(owner, f.config)).status, 'active');
  f.runtime.badPid = true;
  await assert.rejects(privateWorkerStatus(owner, f.config), { reason: 'target_changed' });
});

test('a damaged managed route cannot silently become a daemon route', async t => {
  const f = fixture(t); const result = await f.launch();
  const file = path.join(result.worker.state_dir, 'operation.json');
  const operation = JSON.parse(fs.readFileSync(file)); operation.execution_route = 'damaged-private';
  fs.writeFileSync(file, JSON.stringify(operation));
  const before = f.rpc.length;
  await assert.rejects(f.send(), { reason: 'route_unverified' });
  assert.equal(f.rpc.length, before);
});

function enableRecoveryFixture(f) {
  const original = f.deps.command;
  const recovery = { missing: true, refused: false, launches: 0, proofs: 0, loseLaunch: false, gate: null };
  f.deps.command = async (file, argv, options) => {
    const value = key => argv[argv.indexOf(key) + 1];
    if (argv.includes('status') && recovery.missing) throw new Error('Synthetic missing owner pipe');
    if (argv.some(arg => arg.endsWith('worker_recovery.py'))) {
      recovery.proofs++;
      if (recovery.refused) return JSON.stringify({ verified: false });
      return JSON.stringify({ v: 1, kind: 'completed-private-recovery', verified: true,
        recovery_id: value('--recovery-id'), old_pid: Number(value('--old-pid')), thread_id: f.target,
        name: f.args.name, model: f.runtime.model, effort: f.args.effort, state_dir: value('--state'),
        process_memory_bytes: CAP, codex_home: f.context.env.CODEX_HOME,
        completed_turn_id: 'confirmed-completed', status_sha256: '1'.repeat(64),
        lifecycle_sha256: '2'.repeat(64), operations_sha256: '3'.repeat(64) });
    }
    if (argv.includes('launch') && argv.includes('--recovery-file')) {
      recovery.launches++;
      assert.equal(value('--thread-id'), f.target);
      assert.equal(value('--model'), f.runtime.model);
      assert.equal(value('--effort'), f.args.effort);
      assert.equal(value('--process-memory-bytes'), String(CAP));
      if (recovery.gate) await recovery.gate();
      if (recovery.loseLaunch) throw new Error('Synthetic lost launch acknowledgement');
      const proof = JSON.parse(fs.readFileSync(value('--recovery-file')));
      f.runtime.pid++;
      f.runtime.recovery = { id: proof.recovery_id, previous_pid: proof.old_pid,
        completed_turn_id: proof.completed_turn_id, input_replayed: false };
      recovery.missing = false;
      return JSON.stringify({ pid: f.runtime.pid, status: 'spawned-not-ready' });
    }
    return original(file, argv, options);
  };
  return recovery;
}

test('a proven dead completed private owner recovers its route and sends only the new message once', async t => {
  const f = fixture(t); await f.launch();
  const recovery = enableRecoveryFixture(f);
  const sent = await f.send({ message: 'NEW_AFTER_DEATH', message_id: randomUUID() });
  assert.equal(sent.delivery.status, 'submitted');
  assert.equal(recovery.launches, 1);
  const writes = f.rpc.filter(row => row.method === 'turn/start');
  assert.equal(writes.length, 2);
  assert.match(writes[1].params.input[0].text, /NEW_AFTER_DEATH$/);
  assert.equal(writes.filter(row => row.params.input[0].text.endsWith(f.args.message)).length, 1);
  const owner = workerIndex(f.config.stateDir, [f.target]).get(f.target);
  assert.equal(owner.pid, f.pid + 1);
  assert.equal(owner.ownerRecoveryId, f.runtime.recovery.id);
  assert.equal((await privateWorkerStatus(owner, f.config)).recovery.input_replayed, false);
  assert.equal(f.calls.some(row => row.argv.includes('daemon') || row.argv.includes('proxy')), false);
});

test('unreachable alive/active/paused/unknown owners cannot cause a replacement or permanent claim', async t => {
  const f = fixture(t); await f.launch();
  const recovery = enableRecoveryFixture(f); recovery.refused = true;
  await assert.rejects(f.send(), { reason: 'route_unverified' });
  assert.equal(recovery.launches, 0);
  const owner = workerIndex(f.config.stateDir, [f.target]).get(f.target);
  assert.deepEqual(fs.readdirSync(path.join(owner.state_dir, 'recoveries')), []);
  recovery.refused = false;
  await f.send();
  assert.equal(recovery.launches, 1);
});

test('concurrent route recovery starts one replacement and reuses the verified new owner', async t => {
  const f = fixture(t); await f.launch();
  const recovery = enableRecoveryFixture(f);
  let release, launched;
  const began = new Promise(resolve => { launched = resolve; });
  recovery.gate = () => new Promise(resolve => { release = resolve; launched(); });
  const old = workerIndex(f.config.stateDir, [f.target]).get(f.target);
  const one = ensurePrivateOwner(old, f.config);
  await began;
  const two = ensurePrivateOwner(old, f.config);
  release();
  const owners = await Promise.all([one, two]);
  assert.equal(recovery.launches, 1);
  assert.equal(owners[0].pid, owners[1].pid);
  assert.equal(f.rpc.filter(row => row.method === 'turn/start').length, 1); // original task only
});

test('a lost recovery launch receipt is inspect-only and never starts another replacement', async t => {
  const f = fixture(t); await f.launch();
  const recovery = enableRecoveryFixture(f); recovery.loseLaunch = true;
  await assert.rejects(f.send(), error => error.deliveryUnknown === true);
  await assert.rejects(f.send(), { reason: 'route_unverified' });
  assert.equal(recovery.launches, 1);
  assert.equal(f.rpc.filter(row => row.method === 'turn/start').length, 1);
});

test('status/catalog/reply reads never restore a dead owner as a hidden side effect', async t => {
  const f = fixture(t); await f.launch();
  const recovery = enableRecoveryFixture(f);
  const owner = workerIndex(f.config.stateDir, [f.target]).get(f.target);
  await assert.rejects(privateWorkerStatus(owner, f.config), { reason: 'target_unavailable' });
  const list = await executeBridgeTool('list_codex_threads', {}, f.context);
  assert.equal(list.threads.find(row => row.thread_id === f.target).status, 'unknown');
  await assert.rejects(executeBridgeTool('read_worker_reply', { message_id: f.args.operation_id }, f.context), { reason: 'target_unavailable' });
  assert.equal(recovery.launches, 0);
  assert.equal(recovery.proofs, 0);
});

test('a proven pre-launch setup refusal does not strand a completed worker behind a recovery claim', async t => {
  const f = fixture(t); await f.launch();
  const recovery = enableRecoveryFixture(f);
  f.deps.codex = 'not-an-absolute-executable';
  await assert.rejects(f.send(), { reason: 'setup_incomplete' });
  assert.equal(recovery.launches, 0);
  f.deps.codex = process.execPath;
  await f.send();
  assert.equal(recovery.launches, 1);
  assert.equal(f.rpc.filter(row => row.method === 'turn/start').length, 2);
});
