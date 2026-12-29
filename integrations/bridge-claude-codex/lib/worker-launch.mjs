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
import { codexPeerContent, codexPeerMatches } from './codex-peer.mjs';
import { codexHome } from './codex-settings.mjs';

const UUID = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;
const EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max', 'ultra'];
const hash = text => crypto.createHash('sha256').update(text).digest('hex');
const invalid = message => failure(message, 'invalid_argument');
const unknown = message => failure(message, 'delivery_unconfirmed', { deliveryUnknown: true });

export function validateWorkerInput(args) {
  return validatedFields(args, false);
}

// Handoff preserves the existing title. Only creation imposes a word count.
function validatedFields(args, existing) {
  if (typeof args.operation_id !== 'string' || !UUID.test(args.operation_id)) throw invalid('start_worker requires a UUID operation_id chosen before the call.');
  if (typeof args.name !== 'string' || args.name !== args.name.trim() || /[\r\n/\\\0]/.test(args.name) ||
      args.name.length === 0 || args.name.length > 100 || (!existing && (args.name.split(/\s+/u).length < 2 || args.name.split(/\s+/u).length > 6))) {
    throw invalid('Worker name must contain 2–6 words, without a path or newline.');
  }
  if (typeof args.model !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$/.test(args.model) || !EFFORTS.includes(args.effort))
    throw invalid('Supply an exact Codex model ID and explicit effort.');
  if (typeof args.cwd !== 'string' || !path.isAbsolute(args.cwd)) throw invalid('Worker cwd must be an absolute existing directory.');
  let cwd;
  try { cwd = fs.realpathSync(args.cwd); if (!fs.statSync(cwd).isDirectory()) throw new Error(); }
  catch { throw invalid('Worker cwd must be an absolute existing directory.'); }
  if (typeof args.message !== 'string' || !args.message.trim() || !args.message.isWellFormed() ||
      Buffer.byteLength(args.message, 'utf8') > 65536 || args.message.includes('\0')) throw invalid('Worker message must be nonempty valid Unicode, without NUL, at most 65,536 UTF-8 bytes.');
  return { operation_id: args.operation_id.toLowerCase(), name: args.name, cwd,
    model: args.model, effort: args.effort, message: args.message };
}

function runtimeScript(override, env = {}) {
  const root = fileURLToPath(new URL('../', import.meta.url));
  const installed = env.CLAUDE_CODEX_BRIDGE_INSTALL_ROOT;
  if (!override && installed && (typeof installed !== 'string' || !path.isAbsolute(installed)))
    throw failure('The installed worker runtime root must be an absolute path.', 'setup_incomplete');
  // Native clients may remove an old plugin cache while its MCP process keeps
  // running. The installer already pins its atomic, user-owned stage for both
  // clients. Resolve helpers there on each call, not relative to the old cache.
  // During the short stage rename, the still-present local copy is a fallback.
  for (const filename of override ? [override] : [
    ...(installed ? [path.join(installed, 'worker-host', 'worker_host.py')] : []),
    path.join(root, 'worker-host', 'worker_host.py'),
    path.join(root, '..', 'worker-host', 'worker_host.py')]) {
    try { if (path.isAbsolute(filename) && fs.statSync(filename).isFile()) return fs.realpathSync(filename); } catch {}
  }
  throw failure('The packaged worker-host/worker_host.py runtime is missing.', 'setup_incomplete');
}

const privateLimit = 24 * 1024 ** 3;
const childEnv = env => Object.fromEntries(Object.entries({ ...process.env, ...env, PYTHONUTF8: '1' })
  .filter(([name]) => !/KEY|TOKEN|PASSW|CREDENTIAL|SECRET/i.test(name)));

function command(file, argv, { env, cwd, signal, timeoutMs = 5000, input } = {}) {
  throwIfStopped(signal);
  return new Promise((resolve, reject) => {
    const child = execFile(file, argv, { env: childEnv(env), cwd,
    windowsHide: true, shell: false, timeout: Math.min(timeoutMs, remainingMs(signal)),
    maxBuffer: 1024 * 1024, signal }, (error, stdout) => {
    // Never copy arbitrary child stderr (which may contain local secrets) to MCP.
    if (error) {
      const denied = ['EACCES', 'EPERM'].includes(error.code);
      reject(failure(denied ? 'Worker runtime command was denied.' : 'Worker runtime command failed; inspect its private state directory.',
        denied ? 'access_denied' : 'route_unavailable', { code: error.code }));
    } else resolve(stdout);
    });
    child.stdin?.on('error', () => {}); // exit + the receipt decide success
    child.stdin?.end(input);
  });
}

// A capped worker has a dedicated executor. All traffic, including service
// events and replies, goes to that exact owner, never to a daemon lookalike.
function privateRuntime(config, run) {
  return { run: run ?? config.workerRuntime?.command ?? command,
    python: config.workerRuntime?.python ?? config.env.CLAUDEX_WORKER_PYTHON ?? (process.platform === 'win32' ? 'python' : 'python3'),
    script: runtimeScript(config.workerRuntime?.script, config.env) };
}

export async function privateWorkerStatus(worker, config, { signal, run, timeoutMs = 5000 } = {}) {
  const runtime = privateRuntime(config, run);
  let status;
  try {
    status = JSON.parse(await runtime.run(runtime.python, ['-B', runtime.script, 'status', '--state', worker.state_dir],
      { signal, env: config.env, timeoutMs, cwd: path.dirname(runtime.script) }));
  } catch (error) {
    throwIfStopped(signal);
    if (error.reason === 'access_denied') throw error;
    throw failure('The registered private worker owner did not answer status. No other route was used.', 'target_unavailable');
  }
  if (status?.thread_id !== worker.thread_id || status.pid !== worker.pid || status.execution_route !== 'private' ||
      status.name !== worker.name || (status.registration ?? status).model !== worker.model ||
      (status.registration ?? status).effort !== worker.effort ||
      (status.registration && (status.model !== status.turn_settings?.model || status.effort !== status.turn_settings?.effort)) ||
      !['idle', 'active', 'starting', 'disconnected'].includes(status.status) ||
      status.execution_guard?.process_memory_bytes !== privateLimit ||
      status.execution_guard?.process_memory_limit !== 'windows-private-job-per-process-commit' ||
      (worker.ownerRecoveryId && status.recovery?.id !== worker.ownerRecoveryId))
    throw failure('Private worker identity, configuration or execution guard changed. No input was sent.', 'target_changed');
  return status;
}

function samePrivateWorker(a, b) {
  return b?.privateOwner === true && ['thread_id', 'name', 'cwd', 'model', 'effort', 'state_dir']
    .every(key => a[key] === b[key]);
}

function readReplacementTicket(file) {
  return readBoundedJson(file, 256 * 1024, {
    invalid: () => failure('Replacement ticket is not a bounded regular file.', 'state_unavailable'),
    validate: value => {
      if (!value || value.v !== 1 || value.kind !== 'explicit-terminal-owner-replacement')
        throw failure('Replacement ticket format is invalid.', 'target_unverified');
      return value;
    } });
}

// Sends and the desktop supervisor share this reservation. Pure status,
// catalog and reply reads never claim a thread or submit input.
export async function ensurePrivateOwner(worker, config, { signal, run, replacementTicketFile } = {}) {
  const runtime = privateRuntime(config, run);
  let cause;
  try { await privateWorkerStatus(worker, config, { signal, run: runtime.run }); return worker; }
  catch (error) { cause = error; }
  if (!['target_unavailable', 'target_changed'].includes(cause.reason)) throw cause;
  let current = workerIndex(config.stateDir, [worker.thread_id]).get(worker.thread_id);
  if (!samePrivateWorker(worker, current)) throw failure('The registered private owner changed. Recovery was not attempted.', 'target_changed');
  if (current.pid !== worker.pid || current.ownerEpoch !== worker.ownerEpoch) {
    // Another caller may already have completed the one permitted recovery.
    await privateWorkerStatus(current, config, { signal, run: runtime.run });
    return current;
  }
  const generation = hash(JSON.stringify([current.pid, current.ownerEpoch ?? 'initial']));
  const directory = path.join(current.state_dir, 'recoveries');
  ensureStateDirectory(directory);
  const reservation = path.join(directory, generation + '.json');
  const reuseRecovery = async () => {
    const until = Date.now() + Math.max(0, Math.min(15000, remainingMs(signal) - 6000));
    while (Date.now() < until) {
      throwIfStopped(signal);
      const latest = workerIndex(config.stateDir, [current.thread_id]).get(current.thread_id);
      if (!samePrivateWorker(current, latest)) throw failure('Private worker registration changed during recovery.', 'target_changed');
      if (latest.pid !== current.pid || latest.ownerEpoch !== current.ownerEpoch) {
        await privateWorkerStatus(latest, config, { signal, run: runtime.run });
        return latest;
      }
      let prior;
      try { prior = readOperation(reservation); }
      catch (error) {
        if (error.code === 'ENOENT') throw failure('Recovery was refused before launching. Retry this send after its cause is fixed.', 'route_unverified');
        throw error;
      }
      if (['uncertain', 'refused'].includes(prior.phase)) break;
      await delay(100, undefined, { signal });
    }
    throw failure('This private owner already has a recovery reservation. Inspect it; no second owner or input was started.', 'route_unverified');
  };
  if (fs.existsSync(reservation)) return reuseRecovery();
  if (cause.reason === 'target_changed') throw cause; // a responding wrong owner is never replaced
  let replacementTicket;
  if (replacementTicketFile) {
    if (!path.isAbsolute(replacementTicketFile)) throw invalid('Replacement ticket path must be absolute.');
    replacementTicket = readReplacementTicket(replacementTicketFile);
    if (replacementTicket.kind !== 'explicit-terminal-owner-replacement' || !UUID.test(replacementTicket.recovery_id ?? '') ||
        replacementTicket.thread_id !== current.thread_id || replacementTicket.old_pid !== current.pid ||
        replacementTicket.authorization !== 'replace-owner-only-no-input')
      throw failure('Explicit replacement ticket does not belong to this exact owner.', 'target_unverified');
  }
  const recoveryId = replacementTicket?.recovery_id ?? crypto.randomUUID();
  const operationFile = path.join(current.state_dir, 'operation.json');
  const operation = readOperation(operationFile), operationDigest = hash(JSON.stringify(operation));
  const proofScript = config.workerRuntime?.recoveryScript ?? path.join(path.dirname(runtime.script), 'worker_recovery.py');
  if (!path.isAbsolute(proofScript) || !fs.existsSync(proofScript)) throw failure('The packaged worker recovery proof is missing.', 'setup_incomplete');
  // Pure proof precedes reservation. A temporarily unreachable but still-live
  // owner must not leave a claim that blocks its later legitimate recovery.
  const proof = JSON.parse(await runtime.run(runtime.python, ['-B', proofScript, 'verify', '--state', current.state_dir,
    '--thread-id', current.thread_id, '--old-pid', String(current.pid), '--recovery-id', recoveryId,
    '--name', current.name, '--model', current.model, '--effort', current.effort,
    '--process-memory-bytes', String(privateLimit), ...(replacementTicketFile ? ['--replacement-ticket', replacementTicketFile] : [])],
  { signal, env: config.env, timeoutMs: 8000, cwd: path.dirname(runtime.script) }));
  const recoveredKey = proof?.interrupted_turn_id ? 'interrupted_turn_id' : 'completed_turn_id';
  const terminalTurn = replacementTicket ? proof?.terminal_turn_id : proof?.[recoveredKey];
  const proofValid = proof?.verified === true && proof.kind === (replacementTicket ? 'terminal-private-owner-replacement' : 'completed-private-recovery') && proof.recovery_id === recoveryId &&
      proof.thread_id === current.thread_id && proof.old_pid === current.pid && proof.name === current.name &&
      proof.model === current.model && proof.effort === current.effort && proof.state_dir === current.state_dir &&
      proof.process_memory_bytes === privateLimit && proof.codex_home === codexHome({ env: { ...process.env, ...config.env } }) &&
      typeof terminalTurn === 'string' && terminalTurn && terminalTurn.length <= 256 &&
      (!replacementTicket || proof.terminal_status === replacementTicket.terminal_status && terminalTurn === replacementTicket.terminal_turn_id &&
        ['completed', 'failed'].includes(proof.terminal_status) && [null, 'stop'].includes(proof.prior_hold ?? null)) &&
      ['status_sha256', 'lifecycle_sha256', 'operations_sha256'].every(key => /^[a-f0-9]{64}$/.test(proof[key] ?? ''));
  if (!proofValid) {
    // Another verifier may hold host.lock during the OS process-tree check,
    // before it can create the exclusive reservation. Join that recovery.
    if (['PermissionError', 'BlockingIOError', 'OSError'].includes(proof?.error)) {
      const deadline = Date.now() + Math.min(6500, remainingMs(signal) - 5000);
      while (!fs.existsSync(reservation) && Date.now() < deadline)
        await delay(90, undefined, { signal });
    }
    if (fs.existsSync(reservation)) return reuseRecovery();
    throw failure('Private recovery could not prove the old process exited, its host lock was free and its latest turn completed. No replacement was started.', 'route_unverified');
  }
  let recovery = { v: 1, id: recoveryId, digest: generation, phase: 'reserved', thread_id: current.thread_id, previous_pid: current.pid };
  try { fs.writeFileSync(reservation, JSON.stringify(recovery) + '\n', { flag: 'wx', mode: 0o600 }); }
  catch (error) {
    if (error.code !== 'EEXIST') throw error;
    // Never acquire a second owner for this generation. A concurrent successful
    // replacement can be reused; an interrupted reservation is inspect-only.
    return reuseRecovery();
  }
  const save = phase => { recovery.phase = phase; replaceTextSync(reservation, JSON.stringify(recovery) + '\n'); };
  let launching = false;
  try {
    const proofFile = path.join(directory, recoveryId + '.proof.json');
    fs.writeFileSync(proofFile, JSON.stringify(proof) + '\n', { flag: 'wx', mode: 0o600 });
    recovery.proof_file = proofFile; save('verified');
    const binary = config.workerRuntime?.codex ?? resolveCodexExecutable({ env: { ...process.env, ...config.env } });
    if (!binary || !path.isAbsolute(binary)) throw failure('The native Codex executable for this private route is unavailable.', 'setup_incomplete');
    beforeWrite(signal);
    save('launching'); launching = true;
    const launched = JSON.parse(await runtime.run(runtime.python, ['-B', runtime.script, 'launch', '--state', current.state_dir,
      '--codex', binary, '--cwd', current.cwd, '--name', current.name, '--model', current.model, '--effort', current.effort,
      '--thread-id', current.thread_id, '--claim-unowned', '--process-memory-bytes', String(privateLimit), '--recovery-file', proofFile],
    { signal, env: config.env, timeoutMs: 10000, cwd: current.cwd }));
    if (!Number.isSafeInteger(launched.pid) || launched.pid <= 0 || launched.status !== 'spawned-not-ready')
      throw unknown('Private recovery launch receipt is uncertain. No input was replayed.');
    const candidate = { ...current, pid: launched.pid, ownerEpoch: recoveryId, ownerRecoveryId: recoveryId };
    recovery.new_pid = launched.pid; save('waiting-for-host');
    const until = Date.now() + Math.max(0, Math.min(15000, remainingMs(signal) - 5000));
    let status;
    while (Date.now() < until) {
      throwIfStopped(signal);
      try { status = await privateWorkerStatus(candidate, config, { signal, run: runtime.run, timeoutMs: 2000 }); }
      catch (error) { if (error.reason === 'access_denied') throw error; }
      if (status?.status === 'idle' && status.recovery?.previous_pid === current.pid &&
          (replacementTicket ? status.recovery?.terminal_turn_id === terminalTurn && status.recovery?.terminal_status === proof.terminal_status &&
            status.recovery?.owner_replacement === true && status.recovery?.prior_hold === proof.prior_hold &&
            status.recovery?.maintenance_stop_consumed === (proof.prior_hold === 'stop') && status.lifecycle?.hold == null
            : status.recovery?.[recoveredKey] === terminalTurn) && status.recovery?.input_replayed === false) break;
      status = undefined;
      await delay(100, undefined, { signal });
    }
    if (!status) throw unknown('Recovered private host readiness or terminal proof was not confirmed. Inspect the original reservation.');
    if (hash(JSON.stringify(readOperation(operationFile))) !== operationDigest)
      throw failure('Worker registration changed while recovery was running; it was not overwritten.', 'target_changed');
    const { privateOwner, ownerEpoch, ownerRecoveryId, ...persisted } = candidate;
    operation.worker = persisted;
    if (operation.result?.worker?.thread_id === current.thread_id) operation.result.worker = persisted;
    operation.owner_recovery = { id: recoveryId, previous_pid: current.pid, input_replayed: false,
      ...(replacementTicket ? { terminal_turn_id: terminalTurn, terminal_status: proof.terminal_status,
        prior_hold: proof.prior_hold, maintenance_stop_consumed: proof.prior_hold === 'stop', owner_replacement: true }
        : { [recoveredKey]: terminalTurn }) };
    replaceTextSync(operationFile, JSON.stringify(operation) + '\n');
    save('complete');
    return candidate;
  } catch (error) {
    recovery.error = error.reason ?? 'internal_error';
    // An unknown launch is never repeated. A proven pre-launch failure can
    // release only this attempt's reservation; it did not create any owner.
    try { save(launching ? 'uncertain' : 'refused'); } catch {}
    if (launching) throw unknown('Private owner recovery may have run. No input was replayed; inspect its original reservation before retrying.');
    try {
      if (readOperation(reservation).id === recoveryId) fs.unlinkSync(reservation);
    } catch {}
    throw error;
  }
}

export async function recoverPrivateOwner({ threadId, config, signal, run }) {
  if (!UUID.test(threadId ?? '')) throw invalid('Exact worker UUID required.');
  const worker = workerIndex(config.stateDir, [threadId]).get(threadId);
  if (!worker?.privateOwner) throw failure('No verified private owner.', 'target_unverified');
  const owner = await ensurePrivateOwner(worker, config, { signal, run });
  return { status: 'owner-ready', thread_id: threadId, pid: owner.pid, sent: false };
}

/** Operator maintenance only: records intent, never stops or sends to an owner. */
export async function preparePrivateOwnerReplacement({ threadId, recoveryId, ticketFile, authorize, config, signal, run }) {
  if (!UUID.test(threadId ?? '') || !UUID.test(recoveryId ?? '') || authorize !== true ||
      !path.isAbsolute(ticketFile ?? '') || fs.existsSync(ticketFile))
    throw invalid('Prepare requires an exact thread/recovery UUID, explicit replacement authorization and a new absolute ticket path.');
  const worker = workerIndex(config.stateDir, [threadId]).get(threadId);
  if (!worker?.privateOwner) throw failure('No exact private worker registration was found.', 'target_unverified');
  const runtime = privateRuntime(config, run);
  const script = config.workerRuntime?.recoveryScript ?? path.join(path.dirname(runtime.script), 'worker_recovery.py');
  const ticket = JSON.parse(await runtime.run(runtime.python, ['-B', script, 'prepare-replacement', '--state', worker.state_dir,
    '--thread-id', worker.thread_id, '--old-pid', String(worker.pid), '--recovery-id', recoveryId,
    '--name', worker.name, '--model', worker.model, '--effort', worker.effort,
    '--process-memory-bytes', String(privateLimit), '--authorize-owner-replacement', '--output', ticketFile],
  { signal, env: config.env, timeoutMs: 30000, cwd: path.dirname(runtime.script) }));
  if (ticket.kind !== 'explicit-terminal-owner-replacement' || ticket.thread_id !== threadId ||
      ticket.recovery_id !== recoveryId || ticket.old_pid !== worker.pid || !fs.existsSync(ticketFile) ||
      hash(JSON.stringify(readReplacementTicket(ticketFile))) !== hash(JSON.stringify(ticket)))
    throw failure('No exact pre-stop replacement ticket was recorded. No owner was stopped.', 'route_unverified');
  return { status: 'replacement-prepared', thread_id: threadId, previous_pid: worker.pid,
    recovery_id: recoveryId, terminal_turn_id: ticket.terminal_turn_id, terminal_status: ticket.terminal_status,
    ticket_file: ticketFile, sent: false, stopped: false };
}

/** The operator already stopped the exact completed owner; reuse atomic registration recovery. */
export async function replacePrivateOwner({ threadId, ticketFile, config, signal, run }) {
  if (!UUID.test(threadId ?? '') || !path.isAbsolute(ticketFile ?? '')) throw invalid('Exact thread and absolute replacement ticket are required.');
  const worker = workerIndex(config.stateDir, [threadId]).get(threadId);
  if (!worker?.privateOwner) throw failure('No exact private worker registration was found.', 'target_unverified');
  const ticket = readReplacementTicket(ticketFile);
  if (ticket.thread_id !== threadId || ticket.old_pid !== worker.pid || ticket.kind !== 'explicit-terminal-owner-replacement')
    throw failure('Replacement ticket does not match the current registered owner.', 'target_unverified');
  const replaced = await ensurePrivateOwner(worker, config, { signal, run, replacementTicketFile: ticketFile });
  if (replaced.pid === ticket.old_pid || replaced.ownerRecoveryId !== ticket.recovery_id)
    throw failure('The old owner is still registered. No replacement or input was dispatched.', 'route_unverified');
  return { status: 'owner-replaced', thread_id: threadId, previous_pid: ticket.old_pid, pid: replaced.pid,
    recovery_id: ticket.recovery_id, terminal_turn_id: ticket.terminal_turn_id, terminal_status: ticket.terminal_status,
    model: replaced.model, effort: replaced.effort, sent: false, input_replayed: false };
}

// Local, authenticated owner IPC only. Do not wake, replace, interrupt or
// infer a different thread. The host checks the exact PID again under its lock.
export async function configureWorker({args, config, signal}) {
  const {thread_id:id, model, effort} = args;
  if (!UUID.test(id ?? '') || typeof model !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$/.test(model) ||
      !EFFORTS.includes(effort) || Object.keys(args).some(k=>!['thread_id','model','effort'].includes(k)))
    throw invalid('Specify only the exact worker thread_id, account model ID and effort.');
  const worker=workerIndex(config.stateDir,[id]).get(id.toLowerCase());
  if (!worker?.privateOwner) throw failure('This thread has no verified local private owner.', 'target_unverified');
  const status=await privateWorkerStatus(worker,config,{signal});
  const busy=()=>failure('The worker is busy, held or retrying. Wait for the turn to finish. No settings changed.', 'target_busy');
  if(status.status!=='idle' || status.turn_id || status.pending_requests?.length) throw busy();
  if(status.configuration_version!==2)
    throw failure('This worker needs an idle owner upgrade before its settings can change.', 'setup_incomplete');
  const runtime=privateRuntime(config);
  beforeWrite(signal);
  let result;
  try {
    result=JSON.parse(await runtime.run(runtime.python,['-B',runtime.script,'configure','--state',worker.state_dir,
      '--thread-id',worker.thread_id,'--expected-pid',String(worker.pid),'--model',model,'--effort',effort,'--json-result'],
      {signal,env:config.env,timeoutMs:20000,cwd:path.dirname(runtime.script)}));
  } catch { throw unknown('Worker configuration receipt unavailable. Check its current settings before trying again.'); }
  if(result?.error==='not_idle') throw busy();
  if(result?.error==='unsupported_model_effort') throw invalid('This account does not offer that model and effort. No settings changed.');
  if(result?.error) throw failure('Owner or model catalog unavailable. No settings changed.', 'target_unavailable');
  if(result?.configured!==true || result.thread_id!==worker.thread_id || result.pid!==worker.pid ||
      result.model!==model || result.effort!==effort) throw unknown('Worker did not confirm the requested settings.');
  return {configured:true,thread_id:worker.thread_id,model,effort};
}

export function privateConnection(worker, config, run) {
  const runtime = privateRuntime(config, run);
  return { privateOwner: true, close() {},
    async confirmFailedTurn(threadId, options) {
      if (threadId !== worker.thread_id) return false;
      const {data} = await this.request('thread/turns/list', {threadId,limit:1,sortDirection:'desc',itemsView:'notLoaded'}, options);
      const turn = data?.[0];
      if (!turn?.id || turn.status !== 'failed' || data.length !== 1) return false;
      const owner = await privateWorkerStatus(worker, config, {...options,run:runtime.run});
      const life = owner.lifecycle, last = life?.last_terminal;
      return owner.status === 'idle' && !owner.turn_id && !owner.host_closed && owner.pending_requests?.length === 0 &&
        life?.state === 'failed' && !life.hold && life.current_turn?.id === turn.id &&
        last?.thread_id === threadId && last.turn_id === turn.id && last.status === 'failed';
    },
    async request(method, params, { signal, timeoutMs = 18000 } = {}) {
    if (params?.threadId !== worker.thread_id || !['thread/read','thread/turns/list','thread/items/list','turn/start','thread/queue/add'].includes(method))
      throw failure('Wrong worker owner or method.', 'target_unverified');
    const mutating = !['thread/read', 'thread/turns/list', 'thread/items/list'].includes(method);
    const input = JSON.stringify({method, params});
    if (Buffer.byteLength(input) > 900000) throw invalid('Managed worker input is too large.');
    const status = await privateWorkerStatus(worker, config, { signal, run: runtime.run });
    if (status.status === 'disconnected') throw failure('The private worker is disconnected. No other client was used.', 'target_unavailable');
    if (mutating) beforeWrite(signal);
    let reply;
    try {
      reply = JSON.parse(await runtime.run(runtime.python, ['-B', runtime.script, 'rpc', '--state', worker.state_dir],
        { input, signal, env: config.env, timeoutMs, cwd: path.dirname(runtime.script) }));
      if (!reply || Array.isArray(reply) || typeof reply !== 'object' ||
          Object.hasOwn(reply, 'result') === Object.hasOwn(reply, 'error') ||
          (reply.result && (typeof reply.result !== 'object' || Array.isArray(reply.result)))) throw new Error();
    } catch {
      if (mutating) throw unknown('No receipt from the private worker. Inspect the same operation before retrying.');
      throw failure('Could not reach the registered worker owner. No other client was used.', 'target_unavailable');
    }
    if (reply.error) {
      const { code, message, data } = reply.error;
      const refused = code === -32603 && data == null &&
        /^failed to submit turn input: ActiveTurnNotSteerable \{ turn_kind: (?:Review|Compact) \}$/.test(message);
      if (mutating && !refused) throw unknown('Private worker did not confirm the operation. Check its receipt.');
      throw Object.assign(failure('The worker did not accept this request.', 'target_unavailable'),
        { rpcCode: code, rpcMessage: refused ? message : 'Worker RPC refused', rpcData: data });
    }
    if (method === 'thread/read' && reply.result?.thread?.id !== worker.thread_id)
      throw failure('Worker replied with a different thread.', 'target_changed');
    return reply.result;
  }};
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
  const capped = deps.capped ?? (process.platform === 'win32' && !deps.command);
  const run = deps.command ?? command;
  const script = runtimeScript(deps.script, config.env);
  const python = deps.python ?? config.env.CLAUDEX_WORKER_PYTHON ?? (process.platform === 'win32' ? 'python' : 'python3');
  const binary = deps.codex ?? resolveCodexExecutable({ env: { ...process.env, ...config.env } });
  if (!binary || !path.isAbsolute(binary)) throw failure('A native Codex executable is required for worker launch.', 'setup_incomplete');
  if (!capped && config.env.CLAUDE_CODEX_BRIDGE_DAEMON && /^(off|0|false|no|disabled?)$/i.test(config.env.CLAUDE_CODEX_BRIDGE_DAEMON.trim())) {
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
    if (!capped) await ensureDaemon(config, deps, binary, run, context.signal);
    beforeWrite(context.signal);
    save('launching'); launching = true;
    const launched = JSON.parse(await run(python, [script, 'launch', '--state', state, '--codex', binary,
      ...(capped ? ['--process-memory-bytes', String(privateLimit)] : []),
      '--cwd', input.cwd, '--name', input.name, '--model', input.model, '--effort', input.effort],
    { env: config.env, cwd: input.cwd, signal: context.signal, timeoutMs: 10000 }));
    if (!Number.isSafeInteger(launched.pid) || launched.pid <= 0 || launched.status !== 'spawned-not-ready') throw unknown('Worker launch returned no reliable creation receipt.');
    operation.pid = launched.pid; save('waiting-for-host');
    let status;
    const until = Date.now() + Math.min(15000, remainingMs(context.signal) - 6000);
    while (Date.now() < until) {
      throwIfStopped(context.signal);
      const startupError = path.join(state, 'startup-error.json');
      if (fs.existsSync(startupError)) {
        const problem = JSON.parse(fs.readFileSync(startupError, 'utf8')).type;
        if (['UnsupportedWorkerModel', 'WorkerCatalogUnavailable'].includes(problem)) {
          launching = false;
          if (problem === 'UnsupportedWorkerModel') throw invalid('That model and effort are not available on the current Codex account. No thread was created or task sent.');
          throw failure('Could not verify the Codex account model list. No thread was created or task sent.', 'setup_incomplete');
        }
        throw unknown('Worker host reported startup failure; inspect its private state before retrying.');
      }
      if (fs.existsSync(path.join(state, 'ipc.key'))) {
        try {
          status = JSON.parse(await run(python, [script, 'status', '--state', state],
            { env: config.env, cwd: input.cwd, signal: context.signal, timeoutMs: 2000 }));
          break;
        } catch (error) { if (error.reason === 'access_denied') throw error; }
      }
      await delay(100, undefined, { signal: context.signal });
    }
    if (!status || (capped && (status.execution_route !== 'private' || status.execution_guard?.process_memory_bytes !== privateLimit ||
        status.execution_guard?.process_memory_limit !== 'windows-private-job-per-process-commit')) || !UUID.test(status.thread_id ?? '') || status.pid !== launched.pid || status.status !== 'idle' ||
        status.name !== input.name || status.model !== input.model || status.effort !== input.effort) {
      throw unknown('Worker host readiness/identity was not confirmed. No task was sent; inspect its private state.');
    }
    const worker = { thread_id: status.thread_id.toLowerCase(), name: input.name, cwd: input.cwd, model: input.model,
      effort: input.effort, pid: status.pid, state_dir: state, status: status.status };
    if (capped) operation.execution_route = 'private';
    operation.worker = worker; save('sending');
    const result = await send({ thread_id: worker.thread_id, message: input.message,
      message_id: input.operation_id, transport: 'terminal' }, { model: input.model, effort: input.effort, ...(capped ? { privateWorker: worker } : {}) });
    operation.result = { worker, ...result, summary: 'Worker created and task handed off through the standard peer route.' };
    save('complete');
    return operation.result;
  } catch (error) {
    // If launch may have executed, leave an inspect-only reservation. Never recreate
    // a worker after a lost reply or reroute a message whose delivery is uncertain.
    operation.error = error.reason ?? 'internal_error';
    try { save(launching ? 'uncertain' : operation.pid ? 'refused-before-thread' : 'failed-before-launch'); } catch {}
    if (launching && !error.outcome) throw unknown(`Worker creation/task delivery could not be confirmed. Inspect ${state}; do not start another operation as a retry.`);
    throw error;
  }
}

// Runner-only ownership handoff. This never creates a thread or sends input.
// Consent is recorded while the old standalone app-server is alive, by its
// owning runner (not by a model tool beneath that server). Adoption waits for
// the exact OS process instance to exit; notLoaded alone is never consent.
function handoffIds(args, keys) {
  if (!args || Object.keys(args).some(key => !keys.includes(key)) ||
      !UUID.test(args.thread_id ?? '') || !UUID.test(args.operation_id ?? ''))
    throw invalid('Handoff requires exact thread_id and operation_id UUIDs.');
  return { thread_id: args.thread_id.toLowerCase(), operation_id: args.operation_id.toLowerCase() };
}

function handoffTicket(root, ids) {
  return path.join(root, 'worker-handoffs', ids.thread_id, ids.operation_id + '.json');
}

function readHandoff(file) {
  const meta = fs.lstatSync(file, { throwIfNoEntry: false });
  if (!meta?.isFile() || meta.isSymbolicLink() || meta.size > 32768)
    throw failure('The runner release ticket is missing or invalid.', 'route_unverified');
  const ticket = readBoundedJson(file, 32768, { invalid: () => failure('Unreadable runner release ticket.', 'route_unverified'),
    validate: value => value });
  if (ticket?.v !== 1 || ticket.kind !== 'runner-release' || !UUID.test(ticket.thread_id ?? '') ||
      !UUID.test(ticket.operation_id ?? '') || typeof ticket.cwd !== 'string' || !path.isAbsolute(ticket.cwd) ||
      typeof ticket.codex_home !== 'string' || !path.isAbsolute(ticket.codex_home) ||
      typeof ticket.name !== 'string' || ticket.name !== ticket.name.trim() || /[\r\n/\\\0]/.test(ticket.name) ||
      ticket.name.length === 0 || ticket.name.length > 100 ||
      typeof ticket.model !== 'string' || !/^[A-Za-z0-9._-]{1,100}$/.test(ticket.model) ||
      !EFFORTS.includes(ticket.effort) || !Number.isSafeInteger(ticket.owner?.pid) || ticket.owner.pid <= 0 ||
      typeof ticket.owner.start !== 'string' || !ticket.owner.start || !Number.isSafeInteger(ticket.owner.runner_pid) ||
      ticket.owner.runner_pid <= 0 || typeof ticket.owner.runner_start !== 'string' || !ticket.owner.runner_start)
    throw failure('Invalid runner release ticket.', 'route_unverified');
  return ticket;
}

function handoffRuntime(config, context = {}) {
  const deps = context.workerLaunch ?? {};
  const script = runtimeScript(deps.script, config.env);
  const proof = deps.handoffScript ?? path.join(path.dirname(script), 'owner_handoff.py');
  if (!path.isAbsolute(proof) || !fs.existsSync(proof) || !fs.statSync(proof).isFile())
    throw failure('The packaged owner_handoff.py runtime is missing.', 'setup_incomplete');
  return { deps, script, proof, run: deps.command ?? command,
    python: deps.python ?? config.env.CLAUDEX_WORKER_PYTHON ?? (process.platform === 'win32' ? 'python' : 'python3') };
}

export async function releaseWorker({ args, config, context = {} }) {
  const ids = handoffIds(args, ['thread_id', 'operation_id', 'owner_pid', 'cwd', 'name', 'model', 'effort']);
  if (!Number.isSafeInteger(args.owner_pid) || args.owner_pid <= 0 || typeof args.model !== 'string' ||
      !/^[A-Za-z0-9._-]{1,100}$/.test(args.model)) throw invalid('Supply the runner-owned app-server PID and current model.');
  // Reuse name/cwd/effort validation, without imposing the new-worker model on
  // an existing Lead or changing its configuration.
  const fields = validatedFields({ ...args, message: 'ownership handoff' }, true);
  if (workerIndex(config.stateDir, [ids.thread_id]).has(ids.thread_id))
    throw failure('This worker is already managed. No ownership change was made.', 'target_busy');
  const { deps, proof, run, python } = handoffRuntime(config, context);
  await (deps.probePython ?? checkWorkerPython)(python, config.env, context.signal);
  const file = handoffTicket(config.stateDir, ids);
  ensureStateDirectory(path.dirname(file));
  const answer = JSON.parse(await run(python, [proof, 'release', '--ticket', file,
    '--owner-pid', String(args.owner_pid), '--thread-id', ids.thread_id, '--operation-id', ids.operation_id,
    '--cwd', fields.cwd, '--name', fields.name, '--model', args.model, '--effort', fields.effort,
    '--codex-home', codexHome({ env: { ...process.env, ...config.env } })],
  { env: config.env, cwd: fields.cwd, signal: context.signal, timeoutMs: 20000 }));
  if (answer.status !== 'release-recorded' || answer.thread_id !== ids.thread_id || answer.operation_id !== ids.operation_id)
    throw failure(`Runner consent was not confirmed: ${answer.status === 'handoff-refused' ? answer.error : 'invalid receipt'}. No worker was resumed.`, 'route_unverified');
  return { ...answer, sent: false, next: 'Let this runner close its private app-server cleanly, then adopt with the same IDs.' };
}

export async function adoptWorker({ args, config, context = {} }) {
  const ids = handoffIds(args, ['thread_id', 'operation_id']);
  const file = handoffTicket(config.stateDir, ids), ticket = readHandoff(file);
  if (ticket.thread_id !== ids.thread_id || ticket.operation_id !== ids.operation_id ||
      path.resolve(ticket.codex_home) !== codexHome({ env: { ...process.env, ...config.env } }))
    throw failure('Runner release belongs to another identity or CODEX_HOME.', 'route_unverified');
  const { deps, script, proof, run, python } = handoffRuntime(config, context);
  const capped = deps.capped ?? (process.platform === 'win32' && !deps.command);
  const binary = deps.codex ?? resolveCodexExecutable({ env: { ...process.env, ...config.env } });
  if (!binary || !path.isAbsolute(binary)) throw failure('A native Codex executable is required.', 'setup_incomplete');
  if (!capped && /^(off|0|false|no|disabled?)$/i.test(config.env.CLAUDE_CODEX_BRIDGE_DAEMON?.trim()))
    throw failure('Codex daemon support is disabled. No adoption was attempted.', 'access_denied');
  const actor = { kind: 'codex', id: ids.thread_id };
  const state = path.join(config.stateDir, 'worker-starts', hash(JSON.stringify([actor, ids.operation_id])));
  const operationFile = path.join(state, 'operation.json');
  const digest = hash(JSON.stringify(ticket));
  if (fs.existsSync(operationFile)) {
    const saved = readOperation(operationFile);
    if (saved.kind !== 'worker-handoff' || saved.digest !== digest) throw failure('Handoff operation ID conflict.', 'id_conflict');
    if (saved.phase === 'complete' && saved.result) return saved.result;
    throw unknown('Handoff adoption was already attempted. Inspect its state; never launch a second owner as a retry.');
  }
  const claim = path.join(path.dirname(file), 'claim.json');
  if (fs.existsSync(claim)) throw unknown('This UUID already has a handoff claim. Inspect it; do not start another owner.');
  if (workerIndex(config.stateDir, [ids.thread_id]).has(ids.thread_id))
    throw failure('This thread already has a managed registration.', 'target_busy');
  await (deps.probePython ?? checkWorkerPython)(python, config.env, context.signal);
  // Check immediately before launching; the host repeats this OS proof before
  // opening its daemon connection. A live/reused/denied PID is never guessed.
  const released = JSON.parse(await run(python, [proof, 'verify', '--ticket', file],
    { env: config.env, signal: context.signal, timeoutMs: 20000 }));
  if (released.released !== true || released.thread_id !== ids.thread_id || released.operation_id !== ids.operation_id)
    throw failure(`Old owner release was not confirmed: ${released.status === 'handoff-refused' ? released.error : 'invalid receipt'}.`, 'route_unverified');
  if (!capped) await ensureDaemon(config, deps, binary, run, context.signal);
  ensureStateDirectory(state);
  // One cross-operation claim per UUID, not merely one reservation per caller
  // operation. Two independent adopt calls may never launch rival owners.
  try { fs.writeFileSync(claim, JSON.stringify({ operation_id: ids.operation_id, digest, state_dir: state }) + '\n', { flag: 'wx', mode: 0o600 }); }
  catch (error) { if (error.code === 'EEXIST') throw unknown('This UUID already has a handoff claim. Inspect it; do not start another owner.'); throw error; }
  const operation = { v: 1, kind: 'worker-handoff', actor, operation_id: ids.operation_id, digest,
    phase: 'reserved', handoff: { ticket_file: file } };
  try { fs.writeFileSync(operationFile, JSON.stringify(operation) + '\n', { flag: 'wx', mode: 0o600 }); }
  catch (error) { if (error.code === 'EEXIST') throw unknown('Another adoption owns this operation. Inspect before retrying.'); throw error; }
  const save = phase => { operation.phase = phase; replaceTextSync(operationFile, JSON.stringify(operation) + '\n'); };
  try {
    beforeWrite(context.signal);
    save('launching');
    const launched = JSON.parse(await run(python, [script, 'launch', '--state', state, '--codex', binary,
      ...(capped ? ['--process-memory-bytes', String(privateLimit)] : []),
      '--cwd', ticket.cwd, '--name', ticket.name, '--model', ticket.model, '--effort', ticket.effort,
      '--thread-id', ids.thread_id, '--claim-unowned', '--handoff-file', file],
    { env: config.env, cwd: ticket.cwd, signal: context.signal, timeoutMs: 10000 }));
    if (!Number.isSafeInteger(launched.pid) || launched.pid <= 0 || launched.status !== 'spawned-not-ready') throw unknown('Handoff launch receipt is uncertain.');
    operation.pid = launched.pid; save('waiting-for-host');
    let status;
    const until = Date.now() + Math.min(15000, remainingMs(context.signal) - 1000);
    while (Date.now() < until) {
      throwIfStopped(context.signal);
      if (fs.existsSync(path.join(state, 'startup-error.json'))) throw unknown('Handoff host refused startup; inspect its private state.');
      if (fs.existsSync(path.join(state, 'ipc.key'))) {
        try { status = JSON.parse(await run(python, [script, 'status', '--state', state], { env: config.env, signal: context.signal, timeoutMs: 2000 })); break; }
        catch (error) { if (error.reason === 'access_denied') throw error; }
      }
      await delay(100, undefined, { signal: context.signal });
    }
    const life = readBoundedJson(path.join(state, 'lifecycle.json'), 32768,
      { invalid: () => failure('Invalid handoff lifecycle.', 'route_unverified'), validate: value => value });
    if (!status || (capped && (status.execution_route !== 'private' || status.execution_guard?.process_memory_bytes !== privateLimit ||
        status.execution_guard?.process_memory_limit !== 'windows-private-job-per-process-commit')) || status.thread_id !== ids.thread_id || status.pid !== launched.pid || status.status !== 'idle' ||
        status.name !== ticket.name || status.model !== ticket.model || status.effort !== ticket.effort ||
        life?.status !== 'adopted' || life.thread_id !== ids.thread_id || life.handoff_id !== ids.operation_id)
      throw unknown('Adopted worker identity or unchanged configuration was not confirmed.');
    if (capped) operation.execution_route = 'private';
    operation.worker = { thread_id: ids.thread_id, name: ticket.name, cwd: ticket.cwd, model: ticket.model,
      effort: ticket.effort, pid: status.pid, state_dir: state, status: status.status };
    operation.result = { status: 'adopted', worker: operation.worker, sent: false };
    save('complete');
    return operation.result;
  } catch (error) {
    operation.error = error.reason ?? 'internal_error';
    try { save('uncertain'); } catch {}
    throw unknown('Handoff may have acquired the existing thread. Inspect the original operation; no task was sent and no replacement was created.');
  }
}

// Only an exact start_worker registration can wake a dormant worker.
export function workerIndex(root, ids) {
  const wanted = ids === undefined ? null : new Set([...ids].filter(id => UUID.test(id)).map(id => id.toLowerCase()));
  const workers = new Map();
  if (wanted && !wanted.size) return workers;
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
    if (!['created', 'adopted'].includes(life?.status) || (wanted && !wanted.has(life.thread_id))) continue;
    const id = life.thread_id;
    const op = read('operation.json');
    // Catalog discovery shows only completed registrations. A concurrent
    // creation/handoff is not a second routable owner; exact sends still refuse.
    if (!wanted && op && op.phase !== 'complete') continue;
    if (op?.execution_route !== undefined && !['private', 'daemon'].includes(op.execution_route))
      throw failure('Worker execution route is invalid. No alternate owner was selected.', 'route_unverified');
    if (life.status === 'adopted') {
      const ticketFile = op?.handoff?.ticket_file;
      const ticket = UUID.test(life.handoff_id ?? '') && typeof ticketFile === 'string' && ticketFile === handoffTicket(root, { thread_id: id, operation_id: life.handoff_id })
        ? readHandoff(ticketFile) : null;
      if (op?.v === 1 && op.kind === 'worker-handoff' && op.phase === 'complete' && op.operation_id === life.handoff_id &&
          op.actor?.kind === 'codex' && op.actor.id === id && ticket?.thread_id === id && ticket.operation_id === op.operation_id &&
          op.digest === hash(JSON.stringify(ticket)) && op.worker?.thread_id === id && op.worker.state_dir === state &&
          op.worker.cwd === ticket.cwd && op.worker.model === ticket.model && op.worker.effort === ticket.effort &&
          op.worker.name === ticket.name && hash(JSON.stringify([op.actor, op.operation_id])) === entry.name && !workers.has(id)) {
        workers.set(id, op.execution_route === 'private' ? { ...op.worker, privateOwner: true, state_dir: state,
          ownerEpoch: op.owner_recovery?.id ?? op.operation_id,
          ...(op.owner_recovery?.id ? { ownerRecoveryId: op.owner_recovery.id } : {}) } : op.worker);
        continue;
      }
      throw failure('Adopted worker registration does not match its runner release.', 'route_unverified');
    }
    if (op?.v === 1 && op.phase === 'complete' && op.worker?.thread_id === id &&
        op.result?.delivery?.to?.id === id && op.result.delivery.to.app === 'codex' &&
        op.result.delivery.status === 'submitted' && op.result.delivery.message_id === op.operation_id &&
        hash(JSON.stringify([op.actor, op.operation_id])) === entry.name &&
        typeof op.worker.cwd === 'string' && path.isAbsolute(op.worker.cwd) && !workers.has(id)) {
      workers.set(id, op.execution_route === 'private' ? { ...op.worker, privateOwner: true, state_dir: state,
        ownerEpoch: op.owner_recovery?.id ?? op.operation_id,
        ...(op.owner_recovery?.id ? { ownerRecoveryId: op.owner_recovery.id } : {}) } : op.worker);
      continue;
    }
    throw failure('Worker ownership is not confirmed. Check its launch receipt. No message was sent.', 'route_unverified');
  }
  return workers;
}

const replyAtom = value => typeof value === 'string' && value.length > 0 && value.length <= 256 && !/[\x00-\x1f\x7f]/.test(value);
const replyTurnStatus = value => typeof value === 'string' ? value : value?.type;
const replyCursor = value => value == null ? null : typeof value === 'string' && value.length <= 8192 && !/[\x00-\x1f\x7f]/.test(value) ? value : undefined;

async function replyHealth(worker, config, signal) {
  const runtime = privateRuntime(config);
  try {
    const script = config.workerRuntime?.healthScript ?? path.join(path.dirname(runtime.script), 'worker_health.py');
    const value = JSON.parse(await runtime.run(runtime.python, ['-B', script, '--state', worker.state_dir],
      { signal, env: config.env, timeoutMs: 5000, cwd: path.dirname(script) }));
    if (value?.v === 1 && value.thread_id === worker.thread_id && value.read_only === true &&
        value.action_taken === 'none' && value.host?.alive === true &&
        ['creation_token', 'legacy_exact_argv'].includes(value.host.identity)) return value;
  } catch { throwIfStopped(signal); }
  return null;
}

async function readReplyHistory(connection, { record, messageId, threadId, ownerStatus, health, observer, signal }) {
  const base = { message_id: messageId, thread_id: threadId };
  const unknown = (reason, turnId) => ({ ...base, ...(turnId ? { turn_id: turnId } : {}), status: 'unknown', reason });
  const metadata = await connection.request('thread/read', { threadId, includeTurns: false }, { signal });
  if (metadata?.thread?.id !== threadId) return unknown('worker_reply_identity_unverified');
  const receiptTurn = record.receipt?.method === 'turn/start' && replyAtom(record.receipt.turn_id) ? record.receipt.turn_id : null;
  const turns = new Map(), cursors = new Set();
  let cursor;
  for (let page = 0; page < 4; page++) {
    const result = await connection.request('thread/turns/list', { threadId, limit: 16, sortDirection: 'desc',
      itemsView: 'notLoaded', ...(cursor ? { cursor } : {}) }, { signal });
    if (!Array.isArray(result?.data) || result.data.length > 16) return unknown('worker_reply_history_invalid');
    for (const turn of result.data) {
      if (!replyAtom(turn?.id)) return unknown('worker_reply_history_invalid');
      turns.set(turn.id, replyTurnStatus(turn.status));
    }
    if (receiptTurn && turns.has(receiptTurn)) break;
    const next = replyCursor(result.nextCursor);
    if (next === undefined || (next && cursors.has(next))) return unknown('worker_reply_cursor_invalid');
    if (!next) break;
    cursors.add(next); cursor = next;
  }
  const candidates = receiptTurn ? [receiptTurn] : [...turns.keys()];
  const expected = { fromKind: record.route.from.kind, fromId: record.route.from.id, bridgeMessageId: messageId,
    body: record.message, manual: record.manual === true };
  let budget = 32;
  const matches = [];
  for (const turnId of candidates) {
    let itemCursor, exhausted = false;
    const pages = new Set(), seen = new Map(), items = [];
    while (budget-- > 0) {
      const result = await connection.request('thread/items/list', { threadId, turnId, limit: 20, sortDirection: 'asc',
        ...(itemCursor ? { cursor: itemCursor } : {}) }, { signal });
      if (!Array.isArray(result?.data) || result.data.length > 20) return unknown('worker_reply_history_invalid', turnId);
      for (const entry of result.data) {
        if (entry?.turnId !== turnId || !entry.item || typeof entry.item !== 'object') return unknown('worker_reply_identity_unverified', turnId);
        const item = entry.item;
        if (!['userMessage', 'agentMessage', 'contextCompaction'].includes(item.type) ||
            item.type === 'agentMessage' && item.phase !== 'final_answer') continue;
        if (!replyAtom(item.id)) return unknown('worker_reply_history_invalid', turnId);
        const signature = JSON.stringify(item);
        if (seen.has(item.id)) {
          if (seen.get(item.id) !== signature) return unknown('worker_reply_item_conflict', turnId);
          continue;
        }
        seen.set(item.id, signature); items.push(item);
      }
      const next = replyCursor(result.nextCursor);
      if (next === undefined || (next && pages.has(next))) return unknown('worker_reply_cursor_invalid', turnId);
      if (!next) { exhausted = true; break; }
      pages.add(next); itemCursor = next;
    }
    const found = [];
    for (let index = 0; index < items.length; index++) {
      const item = items[index];
      if (item.type !== 'userMessage') continue;
      const ids = [item.clientId, item.clientUserMessageId, item.message_id].filter(value => typeof value === 'string' && value);
      const text = Array.isArray(item.content) && item.content.every(part => part?.type === 'text' && typeof part.text === 'string')
        ? item.content.map(part => part.text).join('') : null;
      const envelope = text !== null && codexPeerMatches(text, expected);
      if (ids.includes(messageId) || envelope) {
        if (ids.some(id => id !== messageId)) return unknown('message_identity_conflict', turnId);
        // A native client ID can survive display normalization. A contradictory
        // peer envelope is nevertheless never attributed to this sender/body.
        if (text?.startsWith('[Claudex peer ') && !envelope) return unknown('message_origin_conflict', turnId);
        found.push(index);
      }
    }
    if (found.length > 1) return unknown('message_matches_multiple_items', turnId);
    if (found.length === 1) matches.push({ turnId, index: found[0], items, exhausted, status: turns.get(turnId) });
    if (!exhausted) return unknown(found.length ? 'message_received_reply_read_limit' : 'worker_reply_read_limit', turnId);
  }
  if (matches.length !== 1) return unknown(matches.length ? 'message_matches_multiple_turns' : 'message_id_not_found', receiptTurn);
  const match = matches[0];
  // Inputs steered into one turn share its eventual result. A final emitted
  // before a later input or compaction cannot answer the completed whole turn.
  let boundary = match.index;
  for (let index = match.index + 1; index < match.items.length; index++)
    if (['userMessage', 'contextCompaction'].includes(match.items[index].type)) boundary = index;
  const finals = match.items.slice(boundary + 1).filter(item => item.type === 'agentMessage' && item.phase === 'final_answer');
  const exactOwnerRunning = ownerStatus?.status === 'active' && ownerStatus.turn_id === match.turnId;
  const retry = ownerStatus?.lifecycle?.retry ?? health?.retry;
  if (retry?.failed_turn_id === match.turnId && ['waiting', 'dispatching', 'submitted'].includes(retry.state))
    return { ...base, turn_id: match.turnId, status: 'waiting', reason: 'message_received_continuation_pending' };
  if ((health?.classification === 'failed' && health.last_terminal?.turn_id === match.turnId && health.last_terminal.status === 'failed') ||
      (ownerStatus?.lifecycle?.last_terminal?.turn_id === match.turnId && ownerStatus.lifecycle.last_terminal.status === 'failed') ||
      (!observer && match.status === 'failed'))
    return { ...base, turn_id: match.turnId, status: 'failed', reason: 'worker_turn_failed' };
  const healthRunning = ['working', 'waiting', 'silent'].includes(health?.classification) && health.turn_id === match.turnId;
  if (exactOwnerRunning || healthRunning || !observer && match.status === 'inProgress')
    return { ...base, turn_id: match.turnId, status: 'waiting', reason: 'message_received_turn_running' };
  const ownerCompleted = ownerStatus?.lifecycle?.last_terminal?.turn_id === match.turnId &&
    ownerStatus.lifecycle.last_terminal.status === 'completed';
  const healthCompleted = health?.classification === 'completed' && health.last_terminal?.turn_id === match.turnId &&
    health.last_terminal.status === 'completed';
  if (match.status === 'completed' || ownerCompleted || healthCompleted) {
    if (finals.length === 1 && typeof finals[0].text === 'string' && finals[0].text.trim())
      return { ...base, turn_id: match.turnId, status: 'completed', reply: finals[0].text };
    return unknown('final_answer_unavailable_or_ambiguous', match.turnId);
  }
  // A separate native history observer can label a live writer's turn
  // "interrupted". That value proves neither execution nor failure here.
  return unknown('message_received_execution_unconfirmed', match.turnId);
}

/** One bounded, on-demand read. Never resume/start/queue/recover or poll a worker. */
export async function readWorkerReply({ messageId, record, actor, config, signal }) {
  const from = record?.route?.from, to = record?.route?.to;
  if (record?.id !== messageId || from?.kind !== actor.kind || from.id !== actor.id ||
      (from.host_id ?? null) !== (actor.host_id ?? null) || to?.kind !== 'codex' ||
      !UUID.test(to.id ?? '') || to.host_id || record.status !== 'submitted')
    throw failure('No uniquely verified outgoing worker task belongs to this caller and message_id.', 'target_unverified');
  const owner = workerIndex(config.stateDir, [to.id]).get(to.id);
  if (!owner)
    throw failure('The recipient is not a verified Claudex-created worker.', 'target_unverified');
  if (!owner.privateOwner && /^(off|0|false|no|disabled?)$/i.test(config.env.CLAUDE_CODEX_BRIDGE_DAEMON?.trim()))
    throw failure('Codex daemon support is disabled. No worker was opened.', 'access_denied');
  const base = { message_id: messageId, thread_id: to.id };
  const unclear = reason => ({ ...base, status: 'unknown', reason });
  let connection, ownerStatus, health;
  if (owner.privateOwner) {
    try {
      ownerStatus = await privateWorkerStatus(owner, config, { signal });
      connection = privateConnection(owner, config);
      return await readReplyHistory(connection, { record, messageId, threadId: to.id, ownerStatus, observer: false, signal });
    } catch (error) {
      throwIfStopped(signal);
      if (error.reason === 'target_changed' || error.reason === 'target_unverified') return unclear('worker_owner_identity_unverified');
      // Old hosts lack paged RPC; disconnected owners cannot answer at all.
      // An already-running daemon may expose the same native history read-only.
    } finally { connection?.close(); connection = null; }
    health = await replyHealth(owner, config, signal);
  }
  try {
    connection = await openDaemon({ env: config.env, signal, ...(config.daemon ?? {}) });
    return await readReplyHistory(connection, { record, messageId, threadId: to.id, ownerStatus, health, observer: owner.privateOwner === true, signal });
  } catch (error) {
    throwIfStopped(signal);
    return unclear('worker_reply_history_unavailable');
  } finally { connection?.close(); }
}

export async function managedRoute(threadId, config, signal, held, transport = 'auto', checkDesktop) {
  const worker = workerIndex(config.stateDir, [threadId]).get(threadId);
  if (!worker) return null;
  if (!['auto', 'terminal'].includes(transport))
    throw failure('This is a registered background worker. Select auto or terminal to reach its owner. No message was sent.', 'invalid_argument');
  if (!worker.privateOwner && /^(off|0|false|no|disabled?)$/i.test(config.env.CLAUDE_CODEX_BRIDGE_DAEMON?.trim()))
    throw failure('Codex daemon support is disabled. The worker cannot be woken while it is disabled.', 'access_denied');
  if (worker.privateOwner) {
    const owner = await ensurePrivateOwner(worker, config, { signal });
    held.connection = privateConnection(owner, config);
    return { queueRoute: false, allowQueue: false };
  }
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
