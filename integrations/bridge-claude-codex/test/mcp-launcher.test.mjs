// Offline: real stdio runtime and worker threads, fake executor, private temp files.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { PassThrough } from 'node:stream';
import { pathToFileURL } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';
import { runMcpLauncher, runtimeRoot } from '../scripts/mcp-launcher.mjs';

test('only the fixed installed stage is trusted when the old cache disappears', async t => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'bridge-stage-'));
  t.after(() => fs.rmSync(home, { recursive: true, force: true }));
  const root = path.join(home, 'plugins', 'bridge-claude-codex'), cache = path.join(home, 'expired');
  fs.mkdirSync(path.join(root, 'scripts'), {recursive:true});
  fs.mkdirSync(path.join(root, 'config'));
  for (const file of ['mcp.mjs', 'mcp-runtime-worker.mjs']) fs.writeFileSync(path.join(root,'scripts',file), '');
  const manifest = path.join(root, 'config', 'plugin-source.json');
  fs.writeFileSync(manifest, JSON.stringify({name:'other',version:'1.2.15'}));
  assert.equal(await runtimeRoot(cache, root, home), cache);
  fs.writeFileSync(manifest, JSON.stringify({name:'bridge-claude-codex',version:'1.2.15+codex.123'}));
  assert.equal(await runtimeRoot(cache, root, home), root);
  assert.equal(await runtimeRoot(cache, home, home), cache);
  assert.equal(await runtimeRoot(cache, '../relative', home), cache);
});
const serverUrl = new URL('../scripts/mcp.mjs', import.meta.url).href;
async function until(check, ms = 10000) {
  const until = Date.now() + ms;
  while (!check()) { if (Date.now() > until) throw new Error('Fixture timed out.'); await delay(10); }
}
async function fixture(t, { latency = 0, client = 'offline-launcher-fixture' } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'bridge-mcp-launcher-'));
  fs.mkdirSync(path.join(root, 'scripts'));
  const manifest = path.join(root, 'package.json'), log = path.join(root, 'calls.log');
  const version = (value, extra = {}) => {
    fs.writeFileSync(manifest, JSON.stringify({ type: 'module', version: value, latency, ...extra }));
    fs.writeFileSync(path.join(root, 'plugin.json'), JSON.stringify({ version: value }));
  };
  version('fixture-1');
  fs.writeFileSync(path.join(root, 'scripts', 'mcp.mjs'), `
import fs from 'node:fs';
import {setTimeout as delay} from 'node:timers/promises';
import * as base from ${JSON.stringify(serverUrl)};
const settings = JSON.parse(fs.readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
if (settings.broken) throw new Error('Invalid fixture runtime');
export const runtimeVersion = settings.version;
export const runtimeContract = {...base.runtimeContract, ...(settings.changedContract ? {changed:true} : {})};
export const prepareMcpRuntime = base.prepareMcpRuntime;
export function runMcpServer(options) {
  return base.runMcpServer({...options, executor: async (name, args, context) => {
    fs.appendFileSync(${JSON.stringify(log)}, JSON.stringify({version:runtimeVersion,name,pid:process.pid,ppid:process.ppid})+'\\n');
    if (settings.latency) await delay(settings.latency);
    return {sessions:[{session_id:runtimeVersion,title:runtimeVersion,cwd:'/fixture',entrypoint:'cli',status:'idle'}]};
  }});
}
`);
  const input = new PassThrough(), output = new PassThrough(), events = [], responses = [], pending = new Map();
  let buffer = '', id = 0;
  output.on('data', data => {
    const lines = (buffer + data.toString('utf8')).split('\n'); buffer = lines.pop();
    for (const line of lines) if (line) {
      const response = JSON.parse(line); responses.push(response);
      pending.get(response.id)?.(response); pending.delete(response.id);
    }
  });
  const server = runMcpLauncher({ moduleUrl: pathToFileURL(path.join(root, 'scripts', 'mcp.mjs')).href,
    input, output, intervalMs: 15, env: { CLAUDE_CONFIG_DIR: path.join(root, 'claude') }, onRuntime: event => events.push(event) });
  const rpc = (method, params = {}) => new Promise(resolve => {
    const request = { jsonrpc: '2.0', id: ++id, method, params };
    pending.set(request.id, resolve); input.write(JSON.stringify(request) + '\n');
  });
  const notify = (method, params = {}) => input.write(JSON.stringify({ jsonrpc: '2.0', method, params }) + '\n');
  t.after(async () => { input.end(); await server; fs.rmSync(root, { recursive: true, force: true }); });
  await until(() => events.some(event => event.status === 'started'));
  await rpc('initialize', { protocolVersion: '2025-11-25', clientInfo: { name: client, version: '1' }, capabilities: {} });
  notify('notifications/initialized');
  await rpc('ping');
  const calls = () => fs.existsSync(log) ? fs.readFileSync(log, 'utf8').trim().split('\n').filter(Boolean).map(JSON.parse) : [];
  return { root, version, events, responses, calls, rpc, notify, input };
}

test('a new version swaps only a drained runtime and keeps one host initialization', async t => {
  const f = await fixture(t, { latency: 180 });
  const inFlight = f.rpc('tools/call', { name: 'list_claude_sessions', arguments: {} });
  await until(() => f.calls().length === 1);
  f.version('fixture-2');
  await delay(60);
  assert.equal(f.events.filter(event => event.status === 'reloaded').length, 0);
  const first = await inFlight;
  assert.equal(first.result.structuredContent.sessions[0].title, 'fixture-1');
  await until(() => f.events.some(event => event.status === 'reloaded'));
  const second = await f.rpc('tools/call', { name: 'list_claude_sessions', arguments: {} });
  assert.equal(second.result.structuredContent.sessions[0].title, 'fixture-2');
  assert.deepEqual(f.calls().map(call => call.version), ['fixture-1', 'fixture-2']);
  assert.ok(f.events.every(event => event.pid === undefined || event.pid === process.pid));
  assert.ok(f.events.every(event => event.ppid === undefined || event.ppid === process.ppid));
  assert.equal(f.responses.filter(response => response.result?.serverInfo).length, 1);
  assert.equal(f.responses.filter(response => response.method?.startsWith('notifications/')).length, 0);
  const catalog = await f.rpc('tools/list');
  assert.ok(catalog.result.tools.some(tool => tool.name === 'send_to_claude'));
})

test('Claude renegotiates changed catalogs at idle only after finishing the in-flight tool', async t=>{
  const f=await fixture(t,{latency:250,client:'claude-code'});
  const first=f.rpc('tools/call',{name:'list_claude_sessions',arguments:{}});
  await until(()=>f.calls().length===1);
  f.version('fixture-2',{changedContract:true});
  await delay(70);
  assert.equal(f.events.filter(e=>e.status==='reconnecting').length,0);
  assert.equal((await first).result.structuredContent.sessions[0].title,'fixture-1');
  await until(()=>f.events.some(e=>e.status==='reconnecting'));
  assert.equal(f.calls().length,1);
  assert.equal(f.responses.filter(r=>r.result?.tools).length,0);
});
test('Claude keeps the working runtime when candidate startup fails',async t=>{
  const f=await fixture(t,{client:'claude-code'});
  f.version('fixture-2',{changedContract:true,broken:true});
  await until(()=>f.events.some(e=>e.status==='deferred'));
  assert.deepEqual((await f.rpc('ping')).result,{});
  assert.equal(f.events.some(e=>e.status==='reconnecting'),false);
  f.version('fixture-3',{changedContract:true});
  await until(()=>f.events.some(e=>e.status==='reconnecting'));
});

test('unchanged installed version does not create another runtime', async t => {
  const f = await fixture(t);
  for (let i = 0; i < 8; i++) { await f.rpc('ping'); await delay(20); }
  assert.deepEqual(f.events.map(event => event.status), ['started']);
  assert.equal(f.calls().length, 0);
})

test('an incompatible contract retains the old connection and is attempted once per version', async t => {
  const f = await fixture(t);
  f.version('fixture-2', { changedContract: true });
  await until(() => f.events.some(event => event.status === 'deferred'));
  for (let i = 0; i < 5; i++) { await f.rpc('ping'); await delay(20); }
  assert.equal(f.events.filter(event => event.status === 'deferred').length, 1);
  assert.equal(f.events.filter(event => event.status === 'reloaded').length, 0);
  const result = await f.rpc('tools/call', { name: 'list_claude_sessions', arguments: {} });
  assert.equal(result.result.structuredContent.sessions[0].title, 'fixture-1');
  f.version('fixture-3');
  await until(() => f.events.some(event => event.status === 'reloaded' && event.version === 'fixture-3'));
  assert.deepEqual((await f.rpc('ping')).result, {});
})

test('unknown notifications and cancellation still reach the current runtime unchanged', async t => {
  const f = await fixture(t, { latency: 100 });
  f.notify('notifications/fixture-noop', { text: 'không phải một lời nhắn' });
  const request = f.rpc('tools/call', { name: 'list_claude_sessions', arguments: {} });
  await until(() => f.calls().length === 1);
  // The request above is id 3 (initialize, ping, tools/call).
  f.notify('notifications/cancelled', { requestId: 3 });
  await delay(150);
  assert.equal(f.responses.some(response => response.id === 3), false);
  assert.equal(f.calls().length, 1);
  assert.deepEqual((await f.rpc('ping')).result, {});
  void request;
})
