// Real installer + MCP + Python owner-client code, with temporary homes and an
// IPC owner double. No app CLI, signed-in cache, Codex worker or daemon is used.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn, execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { randomUUID } from 'node:crypto';
import { PassThrough } from 'node:stream';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { prepareInstallation, PLUGIN_NAME } from '../scripts/install.mjs';
import { compatibilityFiles } from '../scripts/manifests.mjs';

const read = file => JSON.parse(fs.readFileSync(file, 'utf8'));
const write = (file, value) => fs.writeFileSync(file, JSON.stringify(value, null, 2) + '\n');

test('MCP N keeps sending through real Python IPC after N+1 installer removes every N cache file', { timeout: 45000 }, async t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-runtime-upgrade-'));
  let owner, input, server;
  t.after(async () => {
    input?.end(); if (server) await server;
    if (owner && owner.exitCode == null) { owner.kill(); await once(owner, 'exit'); }
    const resolved = fs.realpathSync(root);
    assert.equal(path.dirname(resolved), fs.realpathSync(os.tmpdir()));
    assert.ok(path.basename(resolved).startsWith('claudex-runtime-upgrade-'));
    fs.rmSync(resolved, { recursive: true });
  });
  const home = path.join(root, 'Temporary home'); fs.mkdirSync(home);
  const env = { HOME: home, USERPROFILE: home, CODEX_HOME: path.join(home, '.codex'),
    CLAUDE_CONFIG_DIR: path.join(home, '.claude'), CLAUDE_CODEX_BRIDGE_STATE_DIR: path.join(home, 'bridge-state') };
  const prepared = prepareInstallation({ homeDir: home, env, log() {} });
  const installed = prepared.destination;
  const oldVersion = read(path.join(installed, 'package.json')).version;
  const cacheParent = path.join(env.CODEX_HOME, 'plugins/cache/personal', PLUGIN_NAME);
  const oldCache = path.join(cacheParent, oldVersion);
  fs.mkdirSync(cacheParent, { recursive: true }); fs.cpSync(installed, oldCache, { recursive: true });
  const pinned = read(path.join(oldCache, 'config/mcp-source.json')).mcpServers[PLUGIN_NAME].env;
  assert.equal(pinned.CLAUDE_CODEX_BRIDGE_INSTALL_ROOT, installed);
  const runtime = await import(pathToFileURL(path.join(oldCache, 'lib/worker-launch.mjs')).href);
  const mcp = await import(pathToFileURL(path.join(oldCache, 'scripts/mcp.mjs')).href);
  await mcp.prepareMcpRuntime();

  const actor = { kind: 'codex', id: randomUUID() }, target = randomUUID();
  const args = { operation_id: randomUUID(), name: 'Kiểm nâng runtime', cwd: root,
    model: 'gpt-6.1-sol', effort: 'high', message: 'Synthetic registration only.' };
  const log = path.join(root, 'received.jsonl'); fs.writeFileSync(log, '');
  const python = process.platform === 'win32' ? 'python' : 'python3';
  const deps = { capped: true, codex: process.execPath, python, probePython: async () => {},
    command: async (_file, argv) => {
      const state = argv[argv.indexOf('--state') + 1];
      if (argv.includes('launch')) {
        owner = spawn(python, ['-B', fileURLToPath(new URL('./fixtures/private-owner-upgrade.py', import.meta.url)),
          path.join(installed, 'worker-host'), state, target, args.name, log],
        { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
        const ready = await new Promise((resolve, reject) => {
          let text = '', stderr = ''; const timer = setTimeout(() => reject(new Error('IPC fixture boot timed out')), 10000);
          owner.stderr.on('data', data => { stderr += data; });
          owner.on('error', reject); owner.on('exit', code => { clearTimeout(timer); reject(new Error('IPC fixture exited: ' + code + ' ' + stderr)); });
          owner.stdout.on('data', data => { text += data; if (text.includes('\n')) { clearTimeout(timer); resolve(JSON.parse(text.split('\n')[0])); } });
        });
        return JSON.stringify({ pid: ready.pid, status: 'spawned-not-ready' });
      }
      assert.ok(argv.includes('status')); return fs.readFileSync(path.join(state, 'fixture-status.json'), 'utf8');
    } };
  const registered = await runtime.startWorker({ args, actor, config: { env: { ...env, ...pinned }, stateDir: env.CLAUDE_CODEX_BRIDGE_STATE_DIR },
    context: { workerLaunch: deps }, send: async data => ({ delivery: {
      message_id: data.message_id, from: { app: 'codex', id: actor.id }, to: { app: 'codex', id: target },
      status: 'submitted', created_at: Date.now() } }) });
  const statusOutput = execFileSync(python, ['-B', path.join(installed, 'worker-host/worker_host.py'), 'status',
    '--state', registered.worker.state_dir], { windowsHide: true, encoding: 'utf8', timeout: 5000,
    env: { ...process.env, ...env, ...pinned } });
  assert.equal(JSON.parse(statusOutput).thread_id, target);

  input = new PassThrough(); const output = new PassThrough(); let serial = 0, partial = '';
  const pending = new Map();
  output.on('data', data => {
    partial += data; const lines = partial.split('\n'); partial = lines.pop();
    for (const line of lines) if (line) { const row = JSON.parse(line); pending.get(row.id)?.(row); pending.delete(row.id); }
  });
  server = mcp.runMcpServer({ input, output, env: { ...env, ...pinned } });
  const rpc = (method, params) => new Promise(resolve => { const id = ++serial; pending.set(id, resolve);
    input.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n'); });
  await rpc('initialize', { protocolVersion: '2024-11-05', clientInfo: { name: 'temporary-upgrade-test', version: '1' } });
  input.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
  const send = messageId => rpc('tools/call', { name: 'send_to_codex', arguments: {
    thread_id: target, message_id: messageId, message: 'One synthetic IPC message.' },
    _meta: { 'x-codex-turn-metadata': { thread_id: actor.id } } });
  const beforeId = randomUUID(), afterId = randomUUID();
  const before = await send(beforeId);
  assert.equal(before.result?.isError, undefined, JSON.stringify(before));
  assert.equal(before.result.structuredContent.delivery.status, 'submitted');

  const source = path.join(root, 'Next bundle'); fs.cpSync(installed, source, { recursive: true });
  const manifest = read(path.join(source, 'config/plugin-source.json'));
  const parts = manifest.version.split('+')[0].split('.').map(Number); parts[2]++;
  manifest.version = parts.join('.'); write(path.join(source, 'config/plugin-source.json'), manifest);
  const pkg = read(path.join(source, 'package.json')); pkg.version = manifest.version; write(path.join(source, 'package.json'), pkg);
  for (const [relative, value] of Object.entries(compatibilityFiles(manifest, read(path.join(source, 'config/mcp-source.json')))))
    write(path.join(source, relative), value);
  fs.mkdirSync(env.CODEX_HOME, { recursive: true });
  fs.writeFileSync(path.join(env.CODEX_HOME, 'config.toml'), `[plugins."${PLUGIN_NAME}@personal"]\nenabled = true\n`);
  fs.mkdirSync(env.CLAUDE_CONFIG_DIR, { recursive: true });
  const settings = path.join(env.CLAUDE_CONFIG_DIR, 'settings.json'); const permissions = { permissions: { deny: ['Bash'], ask: ['Write'] } };
  write(settings, permissions);
  const execute = (app, argv) => {
    const command = argv.join(' ');
    if (command === '--version' || command === 'features list') return 'fixture';
    if (app === 'codex' && command === `plugin add ${PLUGIN_NAME}@personal --json`) {
      // Reproduce the native updater's destructive cache refresh exactly.
      for (const name of fs.readdirSync(cacheParent)) fs.rmSync(path.join(cacheParent, name), { recursive: true });
      fs.cpSync(installed, path.join(cacheParent, read(path.join(installed, 'package.json')).version), { recursive: true });
      return '{}';
    }
    if (app === 'claude' && command === 'plugin marketplace list --json')
      return JSON.stringify([{ name: 'claude-codex-local', source: { source: 'directory', path: installed } }]);
    if (app === 'claude' && command === 'plugin list --json') return JSON.stringify([{
      id: `${PLUGIN_NAME}@claude-codex-local`, scope: 'user', enabled: true, readFromFolder: installed,
      folderVersion: read(path.join(installed, 'package.json')).version }]);
    if (app === 'claude' && command === `plugin update ${PLUGIN_NAME}@claude-codex-local --scope user --json`) return '{}';
    throw new Error('Unexpected client call: ' + app + ' ' + command);
  };
  const installer = await import(pathToFileURL(path.join(source, 'scripts/install.mjs')).href);
  await installer.main(['--all', '--keep-permissions'], { homeDir: home, env, execute, log() {} });
  assert.equal(fs.existsSync(oldCache), false);
  assert.notEqual(read(path.join(installed, 'package.json')).version, oldVersion);
  assert.equal(fs.existsSync(path.join(installed, 'worker-host/worker_host.py')), true);
  const after = await send(afterId);
  assert.equal(after.result?.isError, undefined, JSON.stringify(after));
  assert.equal(after.result.structuredContent.delivery.status, 'submitted');
  assert.equal(after.result.structuredContent.delivery.to.id, target);
  assert.equal(mcp.runtimeVersion, oldVersion, 'the original MCP runtime was not restarted or reimported');
  assert.throws(() => runtime.privateConnection(registered.worker, { env: { ...env,
    ...pinned, CLAUDE_CODEX_BRIDGE_INSTALL_ROOT: undefined }, stateDir: env.CLAUDE_CODEX_BRIDGE_STATE_DIR }),
  { reason: 'setup_incomplete' }, 'without the installed pin the deleted cache really is unusable');
  assert.throws(() => runtime.privateConnection(registered.worker, { env: { ...env, ...pinned },
    workerRuntime: { script: path.join(oldCache, 'worker-host/worker_host.py') } }),
  { reason: 'setup_incomplete' }, 'an explicit runtime override cannot silently select another helper');
  assert.deepEqual(read(settings), permissions);
  assert.deepEqual(fs.readFileSync(log, 'utf8').trim().split('\n').map(JSON.parse).map(row => row.message_id), [beforeId, afterId]);
});
