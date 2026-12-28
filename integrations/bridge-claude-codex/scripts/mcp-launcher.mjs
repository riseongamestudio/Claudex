// The stdio connection belongs to this launcher for its whole lifetime. Only a
// fully drained runtime with an unchanged MCP contract may be replaced.
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import os from 'node:os';
import { Worker } from 'node:worker_threads';
import { createHash } from 'node:crypto';
import { isDeepStrictEqual } from 'node:util';
import { StringDecoder } from 'node:string_decoder';

const manifestNames = ['plugin.json', 'config/plugin-source.json', '.claude-plugin/plugin.json'];
async function installedVersion(root) {
  for (const name of manifestNames) {
    try {
      const value = JSON.parse(await fs.readFile(path.join(root, name), 'utf8')).version;
      if (typeof value !== 'string' || !value || value.length > 100) throw new Error('Invalid runtime version.');
      return value;
    } catch (error) { if (error.code !== 'ENOENT') throw error; }
  }
  throw new Error('No runtime manifest.');
}
// Never import code from an arbitrary environment path. The local installer
// owns one fixed stage. A cached entrypoint can disappear while stdio is live.
export async function runtimeRoot(bundled, pin, home = os.homedir()) {
  const expected = path.join(home, 'plugins', 'bridge-claude-codex');
  if (!pin || !path.isAbsolute(pin) || path.relative(expected, pin) !== '') return bundled;
  try {
    for (const relative of ['plugins', 'plugins/bridge-claude-codex', 'plugins/bridge-claude-codex/scripts',
        'plugins/bridge-claude-codex/config']) {
      if ((await fs.lstat(path.join(home, relative))).isSymbolicLink()) return bundled;
    }
    for (const name of ['config/plugin-source.json', 'scripts/mcp.mjs', 'scripts/mcp-runtime-worker.mjs']) {
      const stat = await fs.lstat(path.join(expected, name));
      if (!stat.isFile() || stat.size > 4 * 1024 * 1024) return bundled;
    }
    const manifest = JSON.parse(await fs.readFile(path.join(expected, 'config/plugin-source.json'), 'utf8'));
    if (manifest.name !== 'bridge-claude-codex' || !/^\d+\.\d+\.\d+(?:[-+][\w.+-]{1,64})?$/.test(manifest.version)) return bundled;
    return expected;
  } catch { return bundled; }
}
async function fingerprint(root) {
  const hash = createHash('sha256');
  let bytes = 0;
  async function add(relative) {
    const file = path.join(root, relative);
    let stat;
    try { stat = await fs.lstat(file); } catch (error) { if (error.code === 'ENOENT') return; throw error; }
    if (stat.isSymbolicLink()) throw new Error('A runtime file is a link.');
    if (stat.isDirectory()) {
      for (const name of (await fs.readdir(file)).sort()) await add(path.join(relative, name));
    } else if (stat.isFile() && /\.(?:mjs|js|cjs|json|html)$/.test(file)) {
      bytes += stat.size;
      if (stat.size > 4 * 1024 * 1024 || bytes > 32 * 1024 * 1024) throw new Error('Runtime fingerprint is too large.');
      hash.update(relative).update('\0').update(await fs.readFile(file)).update('\0');
    }
  }
  for (const name of [...manifestNames, 'package.json', 'lib', 'scripts', 'ui']) await add(name);
  return hash.digest('hex');
}
function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  // Some failures arrive before the caller begins awaiting a worker's ready.
  promise.catch(() => {});
  return { promise, resolve, reject };
}
function bounded(promise, ms = 10000) {
  let timer;
  return Promise.race([promise, new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error('Runtime control timed out.')), ms);
  })]).finally(() => clearTimeout(timer));
}

export async function runMcpLauncher({ moduleUrl, input = process.stdin, output = process.stdout,
  env = process.env, intervalMs = 1000, onRuntime = () => {} } = {}) {
  const bundledRoot = path.resolve(path.dirname(fileURLToPath(moduleUrl)), '..');
  const root = await runtimeRoot(bundledRoot, env.CLAUDE_CODEX_BRIDGE_INSTALL_ROOT);
  const pinned = root !== bundledRoot;
  if (pinned) moduleUrl = pathToFileURL(path.join(root, 'scripts', 'mcp.mjs')).href;
  let active, switching = false, stopped = false, polling = false, serial = 0;
  let initializedRequest, initializedNotification, initializedReply;
  let captureInput = '', captureOutput = '', lastAttempt;
  const inputDecoder = new StringDecoder('utf8'), outputDecoder = new StringDecoder('utf8');
  const workers = new Set(), done = deferred();
  const report = event => { try { onRuntime(event); } catch {} };

  function stop() {
    if (stopped) return;
    stopped = true;
    clearInterval(timer);
    input.off('readable', pump);
    input.unref?.();
    input.off('end', stop); input.off('close', stop); input.off('error', stop);
    output.off('close', stop); output.off('finish', stop); output.off('error', stop);
    process.off('SIGINT', stop); process.off('SIGTERM', stop);
    void Promise.allSettled([...workers].map(async runtime => {
      runtime.worker.postMessage({ type: 'end' });
      try { await bounded(runtime.ended.promise, 12000); } catch {}
      await runtime.worker.terminate();
    })).finally(() => done.resolve());
  }
  function observeInput(data) {
    if (initializedRequest && initializedNotification) return;
    captureInput += inputDecoder.write(data);
    // The runtime diagnoses overlong/invalid input, without an unbounded copy here.
    if (Buffer.byteLength(captureInput) > 2 * 1024 * 1024) { captureInput = ''; return; }
    let newline;
    while ((newline = captureInput.indexOf('\n')) >= 0) {
      const line = captureInput.slice(0, newline); captureInput = captureInput.slice(newline + 1);
      try {
        const message = JSON.parse(line);
        if (message.method === 'initialize' && !initializedRequest) initializedRequest = message;
        if (message.method === 'notifications/initialized') initializedNotification = message;
      } catch {}
    }
  }
  function pump() {
    if (stopped || switching || !active || active.inputBusy || active.outputBusy) return;
    if (!input.readableLength) { input.read(0); return; }
    const data = input.read(Math.min(input.readableLength, 64 * 1024));
    if (!data) return;
    observeInput(data);
    active.inputBusy = true;
    active.worker.postMessage({ type: 'input', id: ++serial, data });
  }
  function startRuntime() {
    const worker = new Worker(new URL('./mcp-runtime-worker.mjs', pinned ? moduleUrl : import.meta.url),
      { workerData: { moduleUrl, env: { ...env }, catalogReconnect: true }, execArgv: [], stdout: true, stderr: true });
    // Runtime diagnostics never become invalid MCP stdout or leak child errors.
    worker.stdout.resume(); worker.stderr.resume();
    const runtime = { worker, ready: deferred(), ended: deferred(), controls: new Map(),
      inputBusy: false, outputBusy: false, phase: 'starting', hidden: '', response: null };
    runtime.decoder = new StringDecoder('utf8');
    workers.add(runtime);
    const failed = () => {
      runtime.ready.reject(new Error('Runtime failed to start.'));
      runtime.response?.reject(new Error('Runtime handshake failed.'));
      for (const pending of runtime.controls.values()) pending.reject(new Error('Runtime stopped.'));
      runtime.controls.clear(); runtime.ended.resolve(); workers.delete(runtime);
      if (active === runtime && !stopped) {
        if (input === process.stdin) process.exitCode = 1;
        stop();
      }
    };
    worker.on('error', failed); worker.on('exit', failed);
    worker.on('message', message => {
      if (message.type === 'ready') { Object.assign(runtime, message); runtime.ready.resolve(runtime); }
      else if (message.type === 'failed') failed();
      else if (message.type === 'ended') runtime.ended.resolve();
      else if (message.type === 'inputAck') { runtime.inputBusy = false; if (runtime === active) pump(); }
      else if (message.type === 'controlReply') {
        const pending = runtime.controls.get(message.id); runtime.controls.delete(message.id);
        if (message.error) pending?.reject(new Error('Runtime control failed.')); else pending?.resolve(message.value);
      } else if (message.type === 'idle' && runtime === active) { void checkUpdate(); }
      else if (message.type === 'output') {
        const data = Buffer.from(message.data);
        if (runtime.phase === 'probe') {
          runtime.hidden += runtime.decoder.write(data);
          if (Buffer.byteLength(runtime.hidden) > 2 * 1024 * 1024) runtime.response?.reject(new Error('Invalid runtime handshake.'));
          const lines = runtime.hidden.split('\n'); runtime.hidden = lines.pop();
          for (const line of lines) if (line) {
            try { runtime.response?.resolve(JSON.parse(line)); } catch { runtime.response?.reject(new Error('Invalid runtime handshake.')); }
          }
          worker.postMessage({ type: 'outputAck', id: message.id });
        } else if (runtime === active && !stopped) {
          if (!initializedReply && initializedRequest) {
            captureOutput += outputDecoder.write(data);
            if (Buffer.byteLength(captureOutput) <= 2 * 1024 * 1024) {
              const lines = captureOutput.split('\n'); captureOutput = lines.pop();
              for (const line of lines) { try { const reply = JSON.parse(line); if (reply.id === initializedRequest.id && reply.result) initializedReply = reply; } catch {} }
            } else captureOutput = '';
          }
          runtime.outputBusy = true;
          output.write(data, () => {
            runtime.outputBusy = false;
            worker.postMessage({ type: 'outputAck', id: message.id });
            pump();
          });
        }
      }
    });
    return runtime;
  }
  function control(runtime, method) {
    const id = ++serial, pending = deferred();
    runtime.controls.set(id, pending);
    runtime.worker.postMessage({ type: 'control', id, method });
    return bounded(pending.promise).finally(() => runtime.controls.delete(id));
  }
  async function discard(runtime) {
    workers.delete(runtime);
    runtime.worker.postMessage({ type: 'end' });
    try { await bounded(runtime.ended.promise, 2000); } catch {}
    await runtime.worker.terminate();
  }
  async function checkUpdate() {
    if (polling || switching || stopped || !active || !initializedReply || !initializedNotification) return;
    polling = true;
    let candidate, frozen = false, version, reason = 'runtime_update_not_safe';
    try {
      version = await installedVersion(root);
      if (version === active.version || version === lastAttempt || active.inputBusy || active.outputBusy) return;
      switching = true;
      // All earlier input frames share this ordered MessagePort. prepare sees
      // their real queues, not an inferred count in this proxy.
      frozen = await control(active, 'prepare');
      if (!frozen) return;
      const before = await fingerprint(root);
      candidate = startRuntime(); candidate.phase = 'probe';
      await bounded(candidate.ready.promise);
      if (candidate.version !== version) {
        reason = 'runtime_changed_during_load'; throw new Error('Runtime version changed.');
      }
      const contractChanged = candidate.contract !== active.contract;
      candidate.response = deferred();
      candidate.worker.postMessage({ type: 'input', id: ++serial, data: Buffer.from(JSON.stringify(initializedRequest) + '\n') });
      const reply = await bounded(candidate.response.promise);
      if (reply.id !== initializedRequest.id || !reply.result?.serverInfo?.name ||
          !reply.result.capabilities?.tools || reply.result.protocolVersion !== initializedReply.result.protocolVersion)
        throw new Error('Candidate cannot complete the current handshake.');
      const initializationChanged = !isDeepStrictEqual(reply.result.capabilities, initializedReply.result.capabilities) ||
        reply.result.instructions !== initializedReply.result.instructions;
      candidate.worker.postMessage({ type: 'input', id: ++serial, data: Buffer.from(JSON.stringify(initializedNotification) + '\n') });
      if (before !== await fingerprint(root) || version !== await installedVersion(root)) {
        reason = 'runtime_changed_during_load'; throw new Error('Runtime changed during load.');
      }
      if (contractChanged || initializationChanged) {
        if (initializedRequest.params?.clientInfo?.name !== 'claude-code') {
          // Codex stdio does not relaunch after EOF. Keep the existing
          // catalog alive until the client refreshes its MCP connection.
          reason = contractChanged ? 'mcp_contract_changed' : 'mcp_initialization_changed';
          throw new Error('This client needs a new handshake.');
        }
        // Exercise discovery on the private worker. No request goes to a
        // chat. An invalid catalog must not cost the caller its old server.
        const probeId = 'claudex-catalog-' + (++serial);
        candidate.response = deferred();
        candidate.worker.postMessage({type:'input', id:++serial, data:Buffer.from(JSON.stringify({
          jsonrpc:'2.0',id:probeId,method:'tools/list',params:{}})+'\n')});
        const catalog = await bounded(candidate.response.promise);
        if (catalog.id!==probeId || !catalog.result?.tools?.some(t=>t.name==='bridge_doctor') ||
            !catalog.result.tools.some(t=>t.name==='send_to_codex') || candidate.worker.threadId < 0 ||
            before !== await fingerprint(root) || version !== await installedVersion(root))
          throw new Error('New catalog could not be verified.');
        // Never drop a frame that arrived during discovery. The old runtime
        // must consume it before a later idle boundary can be used.
        if (input.readableLength || active.inputBusy || active.outputBusy || stopped) return;
        report({status:'reconnecting',version,reason:contractChanged?'mcp_contract_changed':'mcp_initialization_changed'});
        candidate = null; // stop owns both workers
        stop();
        return;
      }
      const previous = active;
      candidate.phase = 'active'; active = candidate; candidate = null;
      frozen = false;
      report({ status: 'reloaded', version: active.version, pid: active.pid, ppid: active.ppid });
      await discard(previous);
    } catch {
      // No host initialize/notification is fabricated, no call is replayed, and
      // no healthy runtime is sacrificed to a failed or incompatible update.
      // A stage can be between renames or partially observed. Retry a transient
      // read after a short delay, but never loop on an incompatible protocol.
      if (version) {
        lastAttempt = version;
        if (reason === 'runtime_update_not_safe' || reason === 'runtime_changed_during_load') {
          const retry = setTimeout(() => { if (lastAttempt === version) lastAttempt = undefined; }, 5000);
          retry.unref();
        }
        report({ status: 'deferred', version, reason });
      }
    } finally {
      if (candidate) await discard(candidate);
      if (frozen && !stopped) { try { await control(active, 'resume'); } catch { stop(); } }
      switching = false; polling = false; pump();
    }
  }
  const timer = setInterval(() => { void checkUpdate(); }, intervalMs); timer.unref();
  input.on('end', stop); input.on('close', stop); input.on('error', stop);
  output.on('close', stop); output.on('finish', stop); output.on('error', stop);
  process.on('SIGINT', stop); process.on('SIGTERM', stop);
  try {
    active = startRuntime(); active.phase = 'active';
    await bounded(active.ready.promise);
    report({ status: 'started', version: active.version, pid: active.pid, ppid: active.ppid });
    if (input.destroyed || input.readableEnded || output.destroyed || output.writableEnded) stop();
    else { input.on('readable', pump); pump(); }
  } catch {
    report({ status: 'failed', reason: 'runtime_start_failed' });
    if (input === process.stdin) process.exitCode = 1;
    stop();
  }
  await done.promise;
}
