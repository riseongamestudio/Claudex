// Framework-owned worker creation. No project outbox or user-supplied caller IDs.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { execFile } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { resolveCodexExecutable } from './codex-binary.mjs';
import { openDaemon, readTerminalThread, DaemonUnavailableError, NOT_RUNNING_MESSAGE } from './codex-daemon.mjs';
import { failure } from './outcome.mjs';
import { ensureStateDirectory } from './state-directory.mjs';
import { readBoundedJson, replaceTextSync } from './state-files.mjs';
import { beforeWrite, remainingMs, throwIfStopped } from './call-time.mjs';
import { codexPeerContent } from './codex-peer.mjs';

const UUID = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;
const EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max', 'ultra'];
const hash = text => crypto.createHash('sha256').update(text).digest('hex');
const invalid = message => failure(message, 'invalid_argument');
const unknown = message => failure(message, 'delivery_unconfirmed', { deliveryUnknown: true });

export function validateWorkerInput(args) {
  if (typeof args.operation_id !== 'string' || !UUID.test(args.operation_id)) throw invalid('start_worker requires a UUID operation_id chosen before the call.');
  if (typeof args.name !== 'string' || args.name !== args.name.trim() || /[\r\n/\\\0]/.test(args.name) ||
      args.name.length > 100 || args.name.split(/\s+/u).length < 2 || args.name.split(/\s+/u).length > 6) {
    throw invalid('Worker name must contain 2–6 words, without a path or newline.');
  }
  if (args.model !== 'gpt-6.1-sol' || !EFFORTS.includes(args.effort)) throw invalid('Worker model must be gpt-6.1-sol and effort must be explicit.');
  if (typeof args.cwd !== 'string' || !path.isAbsolute(args.cwd)) throw invalid('Worker cwd must be an absolute existing directory.');
  let cwd;
  try { cwd = fs.realpathSync(args.cwd); if (!fs.statSync(cwd).isDirectory()) throw new Error(); }
  catch { throw invalid('Worker cwd must be an absolute existing directory.'); }
  if (typeof args.message !== 'string' || !args.message.trim() || !args.message.isWellFormed() ||
      Buffer.byteLength(args.message, 'utf8') > 65536 || args.message.includes('\0')) throw invalid('Worker message must be nonempty valid Unicode, without NUL, at most 65,536 UTF-8 bytes.');
  return { operation_id: args.operation_id.toLowerCase(), name: args.name, cwd,
    model: args.model, effort: args.effort, message: args.message };
}

function runtimeScript(override) {
  const root = fileURLToPath(new URL('../', import.meta.url));
  for (const filename of override ? [override] : [path.join(root, 'worker-host', 'worker_host.py'),
    path.join(root, '..', 'worker-host', 'worker_host.py')]) {
    try { if (path.isAbsolute(filename) && fs.statSync(filename).isFile()) return fs.realpathSync(filename); } catch {}
  }
  throw failure('The packaged worker-host/worker_host.py runtime is missing.', 'setup_incomplete');
}

function command(file, argv, { env, cwd, signal, timeoutMs = 5000 } = {}) {
  throwIfStopped(signal);
  return new Promise((resolve, reject) => execFile(file, argv, { env: { ...process.env, ...env }, cwd,
    windowsHide: true, shell: false, timeout: Math.min(timeoutMs, remainingMs(signal)),
    maxBuffer: 1024 * 1024, signal }, (error, stdout) => {
    // Never copy arbitrary child stderr (which may contain local secrets) to MCP.
    if (error) {
      const denied = ['EACCES', 'EPERM'].includes(error.code);
      reject(failure(denied ? 'Worker runtime command was denied.' : 'Worker runtime command failed; inspect its private state directory.',
        denied ? 'access_denied' : 'route_unavailable', { code: error.code }));
    } else resolve(stdout);
  }));
}

export async function checkWorkerPython(python, env, signal, run = command) {
  let version;
  try {
    version = await run(python, ['-I', '-S', '-c', 'import sys;print("%d.%d"%sys.version_info[:2])'],
      { env, signal, timeoutMs: 3500 });
  } catch (error) {
    throwIfStopped(signal);
    if (error.reason === 'access_denied') throw error;
  }
  const match = /^(\d+)\.(\d+)$/.exec(version?.trim() ?? '');
  if (!match || Number(match[1]) !== 3 || Number(match[2]) < 10)
    throw failure('Worker creation requires Python 3.10 or newer on PATH. Set CLAUDEX_WORKER_PYTHON to its executable if necessary. No worker was started.', 'setup_incomplete');
}

async function ensureDaemon(config, deps, binary, run, signal) {
  const probe = deps.probeDaemon ?? (async () => {
    const connection = await openDaemon({ env: config.env, signal, timeoutMs: 3000, ...(config.daemon ?? {}) });
    connection.close();
  });
  try { await probe(); return; }
  catch (error) {
    if (!(error instanceof DaemonUnavailableError) || error.message !== NOT_RUNNING_MESSAGE) throw error;
  }
  beforeWrite(signal);
  // Start only on the specific connection-refused proof. Never stop/restart a daemon.
  await run(binary, ['app-server', 'daemon', 'start'], { env: config.env, signal, timeoutMs: 10000 });
  await probe();
}

function readOperation(file) {
  return readBoundedJson(file, 256 * 1024, { invalid: () => failure('Worker operation state is unreadable. Inspect it before retrying.', 'state_unavailable'),
    validate: value => {
      if (!value || value.v !== 1 || typeof value.digest !== 'string' || typeof value.phase !== 'string') throw failure('Worker operation state is invalid.', 'state_unavailable');
      return value;
    } });
}

/** `send` must be the existing sender-verified sendMessage path, not worker IPC send. */
export async function startWorker({ args, actor, config, context, send }) {
  const input = validateWorkerInput(args);
  const deps = context.workerLaunch ?? {};
  const run = deps.command ?? command;
  const script = runtimeScript(deps.script);
  const python = deps.python ?? config.env.CLAUDEX_WORKER_PYTHON ?? (process.platform === 'win32' ? 'python' : 'python3');
  const binary = deps.codex ?? resolveCodexExecutable({ env: { ...process.env, ...config.env } });
  if (!binary || !path.isAbsolute(binary)) throw failure('A native Codex executable is required for worker launch.', 'setup_incomplete');
  if (config.env.CLAUDE_CODEX_BRIDGE_DAEMON && /^(off|0|false|no|disabled?)$/i.test(config.env.CLAUDE_CODEX_BRIDGE_DAEMON.trim())) {
    throw failure('Codex daemon support is disabled; start_worker cannot override that setting.', 'access_denied');
  }
  const identity = { kind: actor.kind, id: actor.id, ...(actor.host_id ? { host_id: actor.host_id } : {}) };
  const digest = hash(JSON.stringify({ actor: identity, ...input }));
  ensureStateDirectory(config.stateDir);
  const directory = path.join(config.stateDir, 'worker-starts');
  ensureStateDirectory(directory);
  const state = path.join(directory, hash(JSON.stringify([identity, input.operation_id])));
  ensureStateDirectory(state);
  const file = path.join(state, 'operation.json');
  let operation = { v: 1, actor: identity, operation_id: input.operation_id, digest, phase: 'reserved' };
  try {
    fs.writeFileSync(file, JSON.stringify(operation) + '\n', { flag: 'wx', mode: 0o600 });
  } catch (error) {
    if (error.code !== 'EEXIST') throw error;
    operation = readOperation(file);
    if (operation.digest !== digest) throw failure('Worker operation_id belongs to different launch input. Inspect the original operation.', 'id_conflict');
    if (operation.phase === 'complete' && operation.result) return operation.result;
    throw unknown(`Worker operation is ${operation.phase}; inspect ${state} before taking further action. No new launch or message was sent.`);
  }
  const save = phase => { operation.phase = phase; replaceTextSync(file, JSON.stringify(operation) + '\n'); };
  let launching = false;
  try {
    await (deps.probePython ?? checkWorkerPython)(python, config.env, context.signal);
    await ensureDaemon(config, deps, binary, run, context.signal);
    beforeWrite(context.signal);
    save('launching'); launching = true;
    const launched = JSON.parse(await run(python, [script, 'launch', '--state', state, '--codex', binary,
      '--cwd', input.cwd, '--name', input.name, '--model', input.model, '--effort', input.effort],
    { env: config.env, cwd: input.cwd, signal: context.signal, timeoutMs: 10000 }));
    if (!Number.isSafeInteger(launched.pid) || launched.pid <= 0 || launched.status !== 'spawned-not-ready') throw unknown('Worker launch returned no reliable creation receipt.');
    operation.pid = launched.pid; save('waiting-for-host');
    let status;
    const until = Date.now() + Math.min(15000, remainingMs(context.signal) - 6000);
    while (Date.now() < until) {
      throwIfStopped(context.signal);
      if (fs.existsSync(path.join(state, 'startup-error.json'))) throw unknown('Worker host reported startup failure; inspect its private state before retrying.');
      if (fs.existsSync(path.join(state, 'ipc.key'))) {
        try {
          status = JSON.parse(await run(python, [script, 'status', '--state', state],
            { env: config.env, cwd: input.cwd, signal: context.signal, timeoutMs: 2000 }));
          break;
        } catch (error) { if (error.reason === 'access_denied') throw error; }
      }
      await delay(100, undefined, { signal: context.signal });
    }
    if (!status || !UUID.test(status.thread_id ?? '') || status.pid !== launched.pid || status.status !== 'idle' ||
        status.name !== input.name || status.model !== input.model || status.effort !== input.effort) {
      throw unknown('Worker host readiness/identity was not confirmed. No task was sent; inspect its private state.');
    }
    const worker = { thread_id: status.thread_id.toLowerCase(), name: input.name, cwd: input.cwd, model: input.model,
      effort: input.effort, pid: status.pid, state_dir: state, status: status.status };
    operation.worker = worker; save('sending');
    const result = await send({ thread_id: worker.thread_id, message: input.message,
      message_id: input.operation_id, transport: 'terminal' }, { model: input.model, effort: input.effort });
    operation.result = { worker, ...result, summary: 'Worker created and task handed off through the standard peer route.' };
    save('complete');
    return operation.result;
  } catch (error) {
    // If launch may have executed, leave an inspect-only reservation. Never recreate
    // a worker after a lost reply or reroute a message whose delivery is uncertain.
    operation.error = error.reason ?? 'internal_error';
    try { save(launching ? 'uncertain' : 'failed-before-launch'); } catch {}
    if (launching && !error.outcome) throw unknown(`Worker creation/task delivery could not be confirmed. Inspect ${state}; do not start another operation as a retry.`);
    throw error;
  }
}

// Only an exact start_worker registration can wake a dormant worker.
export function workerIndex(root, ids) {
  const wanted = new Set([...ids].filter(id => UUID.test(id)));
  const workers = new Map();
  if (!wanted.size) return workers;
  const dir = path.join(root, 'worker-starts');
  let entries;
  try { entries = fs.readdirSync(dir, { withFileTypes: true }); }
  catch (e) { if (e.code === 'ENOENT') return workers; throw e; }
  for (const entry of entries) {
    if (!entry.isDirectory() || !/^[0-9a-f]{64}$/.test(entry.name)) continue;
    const state = path.join(dir, entry.name);
    const read = filename => {
      const file = path.join(state, filename);
      const meta = fs.lstatSync(file, { throwIfNoEntry: false });
      if (!meta?.isFile() || meta.size > 262144) return null;
      try { return JSON.parse(fs.readFileSync(file, 'utf8')); } catch { return null; }
    };
    const life = read('lifecycle.json');
    if (life?.status !== 'created' || !wanted.has(life.thread_id)) continue;
    const id = life.thread_id;
    const op = read('operation.json');
    if (op?.v === 1 && op.phase === 'complete' && op.worker?.thread_id === id &&
        op.result?.delivery?.to?.id === id && op.result.delivery.to.app === 'codex' &&
        op.result.delivery.status === 'submitted' && op.result.delivery.message_id === op.operation_id &&
        hash(JSON.stringify([op.actor, op.operation_id])) === entry.name &&
        typeof op.worker.cwd === 'string' && path.isAbsolute(op.worker.cwd) && !workers.has(id)) {
      workers.set(id, op.worker);
      continue;
    }
    throw failure('Worker ownership is not confirmed. Check its launch receipt. No message was sent.', 'route_unverified');
  }
  return workers;
}

/** One on-demand read. Never resume a thread, start a daemon, send, or inspect another turn's reply. */
export async function readWorkerReply({ messageId, record, actor, config, signal }) {
  const from = record?.route?.from, to = record?.route?.to;
  if (record?.id !== messageId || from?.kind !== actor.kind || from.id !== actor.id ||
      (from.host_id ?? null) !== (actor.host_id ?? null) || to?.kind !== 'codex' ||
      !UUID.test(to.id ?? '') || to.host_id || record.status !== 'submitted')
    throw failure('No uniquely verified outgoing worker task belongs to this caller and message_id.', 'target_unverified');
  if (!workerIndex(config.stateDir, [to.id]).has(to.id))
    throw failure('The recipient is not a verified Claudex-created worker.', 'target_unverified');
  if (/^(off|0|false|no|disabled?)$/i.test(config.env.CLAUDE_CODEX_BRIDGE_DAEMON?.trim()))
    throw failure('Codex daemon support is disabled. No worker was opened.', 'access_denied');
  const base = { message_id: messageId, thread_id: to.id };
  const unclear = reason => ({ ...base, status: 'unknown', reason });
  const connection = await openDaemon({ env: config.env, signal, ...(config.daemon ?? {}) });
  try {
    const result = await connection.request('thread/read', { threadId: to.id, includeTurns: true }, { signal });
    const thread = result?.thread;
    if (thread?.id !== to.id || !Array.isArray(thread.turns)) return unclear('thread_identity_or_turns_unavailable');
    const expected = codexPeerContent({ fromKind: from.kind, fromId: from.id, bridgeMessageId: messageId,
      body: record.message, manual: record.manual === true });
    const matches = [];
    for (const turn of thread.turns) {
      if (!Array.isArray(turn?.items) || typeof turn.id !== 'string') continue;
      let found = false, conflict = false;
      for (const item of turn.items) {
        if (item?.type !== 'userMessage') continue;
        const ids = [item.clientId, item.clientUserMessageId, item.message_id, turn.clientUserMessageId, turn.message_id]
          .filter(value => typeof value === 'string' && value);
        const text = Array.isArray(item.content) && item.content.every(part => part?.type === 'text' && typeof part.text === 'string')
          ? item.content.map(part => part.text).join('') : null;
        const exactMarker = record.manual !== true && text === expected;
        if (ids.includes(messageId) || exactMarker) {
          if (ids.some(id => id !== messageId)) conflict = true;
          else found = true;
        }
      }
      if (conflict) return unclear('message_identity_conflict');
      if (found) matches.push(turn);
    }
    if (matches.length !== 1) return unclear(matches.length ? 'message_matches_multiple_turns' : 'message_id_not_found');
    const turn = matches[0];
    if (turn.status === 'inProgress') return { ...base, turn_id: turn.id, status: 'waiting' };
    if (turn.status !== 'completed') return unclear('matched_turn_not_completed');
    const finals = turn.items.filter(item => item?.type === 'agentMessage' && item.phase === 'final_answer');
    if (finals.length !== 1 || typeof finals[0].text !== 'string' || !finals[0].text.trim()) return unclear('final_answer_unavailable_or_ambiguous');
    return { ...base, turn_id: turn.id, status: 'completed', reply: finals[0].text };
  } finally { connection.close(); }
}

export async function managedRoute(threadId, config, signal, held, transport = 'auto', checkDesktop) {
  const worker = workerIndex(config.stateDir, [threadId]).get(threadId);
  if (!worker) return null;
  if (!['auto', 'terminal'].includes(transport))
    throw failure('This is a registered background worker. Select auto or terminal to reach its owner. No message was sent.', 'invalid_argument');
  if (/^(off|0|false|no|disabled?)$/i.test(config.env.CLAUDE_CODEX_BRIDGE_DAEMON?.trim()))
    throw failure('Codex daemon support is disabled. The worker cannot be woken while it is disabled.', 'access_denied');
  const connect = () => openDaemon({ env: config.env, signal, ...(config.daemon ?? {}) });
  let connection;
  try { connection = await connect(); }
  catch (error) {
    // Only the standard daemon may be started. A custom endpoint is never replaced.
    if (config.daemon?.command || !(error instanceof DaemonUnavailableError) || error.message !== NOT_RUNNING_MESSAGE) throw error;
    const binary = resolveCodexExecutable({ env: { ...process.env, ...config.env } });
    if (!binary || !path.isAbsolute(binary)) throw failure('Install the Codex CLI to wake the worker.', 'setup_incomplete');
    await ensureDaemon(config, {}, binary, command, signal);
    connection = await connect();
  }
  try {
    const thread = await readTerminalThread(connection, threadId, {signal});
    if (!thread || thread.status.type === 'systemError') throw failure('Worker unavailable; check its daemon status.', 'target_unavailable');
    if (thread.status.type === 'notLoaded') {
      if (typeof thread.cwd !== 'string' || path.resolve(thread.cwd) !== path.resolve(worker.cwd) ||
          thread.ephemeral || thread.forkedFromId || thread.attachedToThreadId)
        throw failure('Stored worker no longer matches its launch registration. No input was sent.', 'route_unverified');
      const desktop = await checkDesktop?.();
      if (desktop) return { desktop };
      beforeWrite(signal);
      // Never force a writer lock, resume by path, or retry on a second host.
      const reply = await connection.request('thread/resume', { threadId, excludeTurns: true }, { signal, mutating: true });
      if (reply?.thread?.id !== threadId) throw failure('Worker resume identity mismatch. No message was sent.', 'route_unverified');
    }
    held.connection = connection;
    return { queueRoute: false, allowQueue: false };
  } finally { if (held.connection !== connection) connection.close(); }
}
