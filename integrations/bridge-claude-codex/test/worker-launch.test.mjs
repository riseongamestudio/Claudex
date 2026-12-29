// Offline launch, daemon and MCP tests. No live process, thread or plugin is used.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { PassThrough } from 'node:stream';
import { randomUUID } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { sendToTerminalThread } from '../lib/codex-daemon.mjs';
import { privateConnection, configureWorker, checkWorkerPython, managedRoute, startWorker, workerIndex, readWorkerReply } from '../lib/worker-launch.mjs';
import { codexPeerContent } from '../lib/codex-peer.mjs';
import { createSession, recordMessage, finishMessage } from '../lib/store.mjs';
import { executeBridgeTool } from '../lib/bridge-service.mjs';
import { DaemonUnavailableError, NOT_RUNNING_MESSAGE } from '../lib/codex-daemon.mjs';
import { runMcpServer, TOOLS } from '../scripts/mcp.mjs';

test('a failed private turn accepts one fresh input only with a matching idle owner',async t=>{
  const f=fixture(t), {worker}=await f.launch(), threadId=worker.thread_id, id=randomUUID();
  const owner={...worker,execution_route:'private',status:'idle',turn_id:null,pending_requests:[],
    execution_guard:{process_memory_bytes:24*1024**3,process_memory_limit:'windows-private-job-per-process-commit'},
    lifecycle:{state:'failed',current_turn:{id},last_terminal:{thread_id:threadId,turn_id:id,status:'failed',error_code:'http_504'}}};
  const writes=[];
  f.config.workerRuntime={script:f.context.workerLaunch.script};
  const c=privateConnection(worker,f.config,async (_file,argv,{input})=>{
    if(argv[2]==='status')return JSON.stringify(owner);
    const {method,params}=JSON.parse(input);
    if(method==='thread/read')return JSON.stringify({result:{thread:{id:threadId,status:{type:'systemError'}}}});
    if(method==='thread/turns/list')return JSON.stringify({result:{data:[{id,status:'failed'}]}});
    assert.equal(method,'turn/start');writes.push(params);return JSON.stringify({result:{turn:{id:'new'}}});
  });
  const send=()=>sendToTerminalThread(c,{threadId,text:'new input'});
  for(const patch of [{status:'active'},{pending_requests:[{}]},{host_closed:true},{lifecycle:null},
      {lifecycle:{...owner.lifecycle,hold:'stop'}},{lifecycle:{...owner.lifecycle,current_turn:{id:'other'}}}]){
    const old={...owner};Object.assign(owner,patch);await assert.rejects(send);Object.assign(owner,old);delete owner.host_closed;
  }
  await assert.rejects(()=>sendToTerminalThread({...c,privateOwner:false},{threadId,text:'blocked'}));
  assert.equal(writes.length,0);
  assert.equal((await send()).turnId,'new');
  assert.deepEqual(writes.map(x=>x.input[0].text),['new input']);
});

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-worker-launch-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const actor = { kind: 'codex', id: randomUUID() }, target = randomUUID(), pid = 12345;
  const calls = [], sends = [];
  const args = { operation_id: randomUUID(), name: 'Kiểm giao tiếp', cwd: root,
    model: 'gpt-6.1-sol', effort: 'high', message: 'Do this bounded task.' };
  const config = { env: {}, stateDir: path.join(root, 'framework') };
  const deps = { codex: process.execPath, python: process.execPath,
    script: fileURLToPath(new URL('./fixtures/fake-codex-proxy.mjs', import.meta.url)),
    probePython: async () => {}, probeDaemon: async () => {}, command: async (file, argv) => {
      calls.push({ file, argv });
      if (argv[1] === 'launch') {
        const state = argv[argv.indexOf('--state') + 1];
        fs.writeFileSync(path.join(state, 'ipc.key'), 'synthetic-test-only');
        return JSON.stringify({ pid, status: 'spawned-not-ready' });
      }
      if (argv[1] === 'status') return JSON.stringify({ pid, thread_id: target, status: 'idle',
        name: args.name, model: args.model, effort: args.effort });
      return '{}';
    } };
  const context = { workerLaunch: deps };
  const send = async (input, turn) => {
    sends.push({ input, turn });
    return { delivery: { message_id: input.message_id, from: { app: actor.kind, id: actor.id },
      to: { app: 'codex', id: target }, message: input.message, status: 'submitted', created_at: Date.now() },
    outcome: { reason: 'submitted', delivered: true, retry: 'no' } };
  };
  return { root, args, actor, target, config, context, calls, sends, send,
    launch: override => startWorker({ args, actor, config, context, send, ...override }) };
}

test('configure_worker verifies the registered live process and refuses busy or stale owners without dispatch', async t => {
  const f=fixture(t);
  const {worker}=await f.launch();
  fs.writeFileSync(path.join(worker.state_dir,'lifecycle.json'),JSON.stringify({status:'created',thread_id:f.target}));
  const state=path.join(worker.state_dir,'operation.json');
  const op=JSON.parse(fs.readFileSync(state));
  op.execution_route='private';
  fs.writeFileSync(state,JSON.stringify(op));
  const args={thread_id:f.target,model:'gpt-6.3-astra',effort:'low'};
  const owner={...worker,execution_route:'private',status:'idle',configuration_version:2,
    execution_guard:{process_memory_bytes:24*1024**3,process_memory_limit:'windows-private-job-per-process-commit'}};
  const writes=[];
  let error;
  f.config.workerRuntime={script:f.context.workerLaunch.script,command:async(_file,argv)=>{
    if(argv[2]==='status') return JSON.stringify(owner);
    assert.equal(argv[2],'configure');
    assert.equal(argv[argv.indexOf('--expected-pid')+1],String(worker.pid));
    writes.push(argv);
    return JSON.stringify(error ? {error} : {configured:true,pid:worker.pid,...args});
  }};
  const run=(input=args)=>configureWorker({args:input,config:f.config,signal:AbortSignal.timeout(30000)});
  assert.deepEqual(await run(),{configured:true,...args});
  owner.status='active';
  await assert.rejects(run(),{reason:'target_busy'});
  owner.status='idle';
  owner.configuration_version=1;
  await assert.rejects(run(),{reason:'setup_incomplete'});
  await assert.rejects(run({...args,state_dir:'unexpected'}),{reason:'invalid_argument'});
  assert.equal(writes.length,1);
  owner.configuration_version=2;
  error='not_idle';
  await assert.rejects(run(),{reason:'target_busy'});
  error='unsupported_model_effort';
  await assert.rejects(run(),{reason:'invalid_argument'});
  assert.equal(f.sends.length,1);
  const tool=TOOLS.find(t=>t.name==='configure_worker');
  assert.deepEqual(tool.inputSchema.required,['thread_id','model','effort']);
  assert.equal(tool.annotations.readOnlyHint,false);
});

test('one launch and standard send with explicit configuration; unchanged operation returns saved target', async t => {
  const f = fixture(t);
  const result = await f.launch();
  assert.equal(result.worker.thread_id, f.target);
  assert.equal(result.worker.model, 'gpt-6.1-sol');
  assert.equal(result.worker.effort, 'high');
  assert.deepEqual(f.sends[0].turn, { model: 'gpt-6.1-sol', effort: 'high' });
  assert.equal(f.sends[0].input.message_id, f.args.operation_id);
  assert.equal(f.sends[0].input.transport, 'terminal');
  assert.deepEqual(await f.launch(), result);
  assert.equal(f.calls.filter(call => call.argv[1] === 'launch').length, 1);
  assert.equal(f.sends.length, 1);
  const launch = f.calls.find(call => call.argv[1] === 'launch').argv;
  assert.equal(launch[launch.indexOf('--cwd') + 1], fs.realpathSync(f.root));
  assert.equal(launch[launch.indexOf('--effort') + 1], 'high');
  assert.equal(launch.includes('--claim-unowned'), false);
  await assert.rejects(f.launch({ args: { ...f.args, message: 'changed' } }), { reason: 'id_conflict' });
});

test('each actor owns its operation namespace, not caller supplied source fields', async t => {
  const f = fixture(t);
  const one = await f.launch();
  const two = await f.launch({ actor: { kind: 'codex', id: randomUUID() } });
  assert.notEqual(one.worker.state_dir, two.worker.state_dir);
  assert.equal(f.calls.filter(call => call.argv[1] === 'launch').length, 2);
});

test('all invalid arguments are rejected before probe, mutation, launch or send', async t => {
  const f = fixture(t);
  let probes = 0; f.context.workerLaunch.probeDaemon = async () => { probes++; };
  for (const patch of [{ operation_id: 'task' }, { name: 'one' }, { name: 'a/b task' },
    { cwd: 'relative' }, { cwd: path.join(f.root, 'missing') }, { effort: undefined },
    { model: '--invalid-model' }, { model: 'bad model' }, { model: null }, { message: '\0broken' }, { message: '' }]) {
    await assert.rejects(f.launch({ args: { ...f.args, ...patch } }), { reason: 'invalid_argument' });
  }
  assert.equal(probes, 0); assert.equal(f.calls.length, 0); assert.equal(f.sends.length, 0);
  assert.equal(fs.existsSync(f.config.stateDir), false);
});

test('daemon absent proof starts daemon once and probes again, never restarts', async t => {
  const f = fixture(t); let probes = 0;
  f.context.workerLaunch.probeDaemon = async () => { if (++probes === 1) throw new DaemonUnavailableError(NOT_RUNNING_MESSAGE); };
  await f.launch();
  assert.equal(probes, 2);
  assert.deepEqual(f.calls[0].argv, ['app-server', 'daemon', 'start']);
  assert.equal(f.calls.filter(call => call.argv.includes('restart') || call.argv.includes('stop')).length, 0);
});

test('unclear or denied daemon probe cannot start or launch anything', async t => {
  for (const error of [new DaemonUnavailableError('connection timed out'), Object.assign(new Error('denied'), { reason: 'access_denied' })]) {
    const f = fixture(t);
    f.context.workerLaunch.probeDaemon = async () => { throw error; };
    await assert.rejects(f.launch());
    assert.equal(f.calls.length, 0); assert.equal(f.sends.length, 0);
  }
});

test('daemon opt-out remains a denial even on the create tool', async t => {
  const f = fixture(t); f.config.env.CLAUDE_CODEX_BRIDGE_DAEMON = 'off';
  await assert.rejects(f.launch(), { reason: 'access_denied' });
  assert.equal(f.calls.length, 0);
});

test('launch response loss or uncertain send cannot create a second worker', async t => {
  for (const phase of ['launch', 'send']) {
    const f = fixture(t);
    if (phase === 'launch') f.context.workerLaunch.command = async () => { throw new Error('lost reply'); };
    else f.send = async () => { throw Object.assign(new Error('uncertain delivery'), { deliveryUnknown: true }); };
    await assert.rejects(f.launch({ send: f.send }), error => error.deliveryUnknown === true);
    await assert.rejects(f.launch({ send: f.send }), error => error.deliveryUnknown === true);
    assert.equal(f.calls.filter(call => call.argv[1] === 'launch').length, phase === 'launch' ? 0 : 1);
  }
});

test('concurrent same operation is inspect-only while the first launch is in progress', async t => {
  const f = fixture(t); let release;
  f.context.workerLaunch.probeDaemon = () => new Promise(resolve => { release = resolve; });
  const first = f.launch();
  await assert.rejects(f.launch(), error => error.deliveryUnknown === true);
  release(); await first;
  assert.equal(f.sends.length, 1);
});

test('readiness mismatch never dispatches a task to an unverified thread', async t => {
  const f = fixture(t), original = f.context.workerLaunch.command;
  f.context.workerLaunch.command = async (file, argv) => argv[1] === 'status'
    ? JSON.stringify({ pid: 9, thread_id: f.target, status: 'idle' }) : original(file, argv);
  await assert.rejects(f.launch(), error => error.deliveryUnknown === true);
  assert.equal(f.sends.length, 0);
});

test('MCP tools/call start_worker uses metadata, standard routing and explicit turn model/effort', async t => {
  const f = fixture(t);
  const scenario = path.join(f.root, 'scenario.json'), log = path.join(f.root, 'daemon.log');
  fs.writeFileSync(log, '');
  fs.writeFileSync(scenario, JSON.stringify({ logFile: log, threads: [{ id: f.target, status: { type: 'idle' } }] }));
  const registryDir = path.join(f.root, 'empty-registry'); fs.mkdirSync(registryDir);
  const input = new PassThrough(), output = new PassThrough();
  const replies = new Map(); let partial = '';
  output.on('data', chunk => {
    partial += chunk.toString();
    const lines = partial.split('\n'); partial = lines.pop();
    for (const line of lines) if (line) { const reply = JSON.parse(line); replies.get(reply.id)?.(reply); }
  });
  const server = runMcpServer({ input, output, env: {}, executor: (name, args, context) => executeBridgeTool(name, args,
    { ...context, stateDir: f.config.stateDir, registryDir, workerLaunch: f.context.workerLaunch,
      daemon: { command: process.execPath, args: [fileURLToPath(new URL('./fixtures/fake-codex-proxy.mjs', import.meta.url)), scenario] } }) });
  let next = 0;
  const rpc = (method, params) => new Promise(resolve => { const id = ++next; replies.set(id, resolve);
    input.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n'); });
  try {
    await rpc('initialize', { protocolVersion: '2024-11-05', clientInfo: { name: 'offline-test' } });
    input.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
    const catalog = await rpc('tools/list', {});
    const tool = catalog.result.tools.find(row => row.name === 'start_worker');
    assert.equal(tool.annotations.readOnlyHint, false);
    assert(tool.inputSchema.required.includes('effort'));
    const response = await rpc('tools/call', { name: 'start_worker', arguments: { ...f.args, include_message: false },
      _meta: { 'x-codex-turn-metadata': { thread_id: f.actor.id } } });
    assert.equal(response.result.isError, undefined, JSON.stringify(response));
    const result = response.result.structuredContent;
    assert.equal(result.worker.thread_id, f.target);
    assert.equal(result.delivery.from.id, f.actor.id);
    assert.equal(Object.hasOwn(result.delivery, 'message'), false);
    const requests = fs.readFileSync(log, 'utf8').trim().split('\n').map(JSON.parse);
    const turn = requests.find(row => row.method === 'turn/start');
    assert.equal(turn.params.model, 'gpt-6.1-sol'); assert.equal(turn.params.effort, 'high');
    assert.equal(turn.params.clientUserMessageId, f.args.operation_id);
    const replay = await rpc('tools/call', { name: 'start_worker', arguments: f.args,
      _meta: { 'x-codex-turn-metadata': { thread_id: f.actor.id } } });
    assert.equal(replay.result.structuredContent.worker.thread_id, f.target);
    assert.equal(fs.readFileSync(log, 'utf8').trim().split('\n').map(JSON.parse).filter(row => row.method === 'turn/start').length, 1);
    const invalid = await rpc('tools/call', { name: 'start_worker', arguments: { ...f.args, effort: undefined },
      _meta: { 'x-codex-turn-metadata': { thread_id: f.actor.id } } });
    assert.equal(invalid.result.isError, true);
    const unauthenticated = await rpc('tools/call', { name: 'start_worker', arguments: { ...f.args, operation_id: randomUUID() }, _meta: {} });
    assert.equal(unauthenticated.result.isError, true);
    const forged = await rpc('tools/call', { name: 'start_worker', arguments: { ...f.args, actor: 'forged' },
      _meta: { 'x-codex-turn-metadata': { thread_id: f.actor.id } } });
    assert.equal(forged.result.isError, true);
    assert.equal(f.calls.filter(row => row.argv[1] === 'launch').length, 1);
  } finally { input.end(); await server; }
});

test('only verified worker registrations are listed and a Desktop override cannot steal them', async t => {
  const f = fixture(t);
  const { worker } = await f.launch();
  const life = path.join(worker.state_dir, 'lifecycle.json');
  fs.writeFileSync(life, JSON.stringify({ status: 'created', thread_id: f.target }));
  const other = randomUUID();
  const index = workerIndex(f.config.stateDir, [other, f.target, f.target]);
  assert.deepEqual([...index.keys()], [f.target]);
  assert.deepEqual(index.get(f.target), worker);
  await assert.rejects(managedRoute(f.target, f.config, undefined, {}, 'desktop'), { reason: 'invalid_argument' });
  f.config.env.CLAUDE_CODEX_BRIDGE_DAEMON = 'off';
  await assert.rejects(managedRoute(f.target, f.config, undefined, {}), { reason: 'access_denied' });
  assert.equal(await managedRoute(other, f.config, undefined, {}), null);
  const file = path.join(worker.state_dir, 'operation.json');
  const op = JSON.parse(fs.readFileSync(file));
  op.result.delivery.to.id = other;
  fs.writeFileSync(file, JSON.stringify(op));
  assert.throws(() => workerIndex(f.config.stateDir, [f.target]), { reason: 'route_unverified' });
});

test('worker Python preflight handles unavailable, old and usable versions before creating a worker', async () => {
  const probe = result => checkWorkerPython('python', {}, undefined, async () => result);
  await probe('3.10\r\n');
  await probe('3.13');
  for (const invalid of ['3.9', '2.7', 'unknown', '']) await assert.rejects(probe(invalid), { reason: 'setup_incomplete' });
  await assert.rejects(checkWorkerPython('python', {}, undefined, async () => { throw new Error('missing'); }),
    { reason: 'setup_incomplete' });
});

async function replyFixture(t) {
  const f = fixture(t);
  const { worker } = await f.launch();
  fs.writeFileSync(path.join(worker.state_dir, 'lifecycle.json'), JSON.stringify({ status: 'created', thread_id: f.target }));
  const record = { id: f.args.operation_id, route: { from: f.actor, to: { kind: 'codex', id: f.target } },
    message: f.args.message, status: 'submitted', manual: false };
  const log = path.join(f.root, 'read.log'), scenario = path.join(f.root, 'read.json');
  fs.writeFileSync(log, '');
  f.config.daemon = { command: process.execPath, args: [fileURLToPath(new URL('./fixtures/fake-codex-proxy.mjs', import.meta.url)), scenario], timeoutMs: 2000 };
  const user = { type: 'userMessage', clientId: record.id, content: [{ type: 'text', text: codexPeerContent({
    fromKind: f.actor.kind, fromId: f.actor.id, bridgeMessageId: record.id, body: record.message }) }] };
  const final = { type: 'agentMessage', phase: 'final_answer', text: 'EXACT_WORKER_RESULT' };
  const configure = (turns, extra = {}) => fs.writeFileSync(scenario, JSON.stringify({ logFile: log,
    threads: [{ id: f.target, status: { type: 'idle' }, turns }], ...extra }));
  const read = overrides => readWorkerReply({ messageId: record.id, record, actor: f.actor, config: f.config, ...overrides });
  return { ...f, worker, record, user, final, configure, read,
    requests: () => fs.readFileSync(log, 'utf8').trim().split('\n').filter(Boolean).map(JSON.parse) };
}

test('worker reply reads only the exact completed turn and never opens, resumes or sends', async t => {
  const f = await replyFixture(t);
  f.configure([{ id: 'other', status: 'completed', items: [{ ...f.final, text: 'PRIVATE_OTHER_TURN' }] },
    { id: 'matching', status: 'completed', items: [f.user, { ...f.final, phase: 'commentary', text: 'PRIVATE_COMMENTARY' }, f.final] }]);
  assert.deepEqual(await f.read(), { message_id: f.record.id, thread_id: f.target, turn_id: 'matching', status: 'completed', reply: f.final.text });
  const requests = f.requests().filter(row => !['initialize', 'initialized'].includes(row.method));
  assert.deepEqual(requests[0], { method: 'thread/read', params: { threadId: f.target, includeTurns: false } });
  assert.equal(requests.some(row => !['thread/read', 'thread/turns/list', 'thread/items/list'].includes(row.method)), false);
  assert.ok(requests.filter(row => row.method === 'thread/turns/list').every(row => row.params.itemsView === 'notLoaded'));
  assert.equal(requests.some(row => row.params?.includeTurns === true), false);
});

test('worker reply accepts an exact verified peer marker when client ID is absent', async t => {
  const f = await replyFixture(t);
  const { clientId, ...user } = f.user;
  f.configure([{ id: 'matching', status: 'completed', items: [user, f.final] }]);
  assert.equal((await f.read()).reply, f.final.text);
});

test('worker reply accepts a persisted client ID independently of display text', async t => {
  const f = await replyFixture(t);
  f.configure([{ id: 'matching', status: 'completed', items: [
    { type: 'userMessage', clientId: f.record.id, content: [{ type: 'text', text: 'display text normalized by host' }] }, f.final] }]);
  assert.equal((await f.read()).reply, f.final.text);
});

test('paged compact and steer share the final of the exact receipt turn for both inputs', async t => {
  const f = await replyFixture(t);
  const secondId = randomUUID(), secondBody = 'Later bounded task in the same turn.';
  const second = { type: 'userMessage', clientId: secondId, content: [{ type: 'text', text: codexPeerContent({
    fromKind: f.actor.kind, fromId: f.actor.id, bridgeMessageId: secondId, body: secondBody }) }] };
  const receipt = { method: 'turn/start', turn_id: 'bound-turn' };
  f.record.receipt = receipt;
  f.configure([{ id: 'bound-turn', status: 'completed', items: [f.user,
    { ...f.final, text: 'PRE_COMPACT_FINAL' }, { type: 'contextCompaction' }, second,
    { ...f.final, phase: 'commentary', text: 'COMMENTARY' }, f.final] },
    { id: 'unrelated', status: 'completed', items: [f.user, { ...f.final, text: 'OTHER_TURN' }] }], { itemPageSize: 2, turnPageSize: 1 });
  const opener = await f.read();
  const steer = await f.read({ messageId: secondId, record: { ...f.record, id: secondId, message: secondBody } });
  assert.equal(opener.status, 'completed'); assert.equal(steer.status, 'completed');
  assert.equal(opener.reply, f.final.text); assert.equal(steer.reply, f.final.text);
  assert.equal(opener.turn_id, 'bound-turn'); assert.equal(steer.turn_id, 'bound-turn');
  assert.ok(f.requests().some(row => row.method === 'thread/items/list' && row.params.cursor));
  assert.ok(f.requests().filter(row => row.method === 'thread/items/list').every(row => row.params.turnId === 'bound-turn'));
});

test('finals before compact or a later input never satisfy a completed shared turn', async t => {
  const f = await replyFixture(t);
  for (const boundary of [{ type: 'contextCompaction' }, { type: 'userMessage', content: [{ type: 'text', text: 'later task' }] }]) {
    f.configure([{ id: 'matching', status: 'completed', items: [f.user, f.final, boundary,
      { ...f.final, phase: 'commentary', text: 'STILL_WORKING' }] }]);
    const reply = await f.read();
    assert.equal(reply.status, 'unknown'); assert.equal(Object.hasOwn(reply, 'reply'), false);
  }
});

test('worker reply rejects a valid client ID paired with another sender envelope', async t => {
  const f = await replyFixture(t);
  f.configure([{ id: 'matching', status: 'completed', items: [{ ...f.user, content: [{ type: 'text',
    text: codexPeerContent({ fromKind: f.actor.kind, fromId: randomUUID(), bridgeMessageId: f.record.id, body: f.record.message }) }] }, f.final] }]);
  assert.equal((await f.read()).reason, 'message_origin_conflict');
});

test('worker reply still matches the historical peer frame', async t => {
  const f = await replyFixture(t);
  const { clientId, ...user } = f.user;
  user.content = [{ type: 'text', text: f.user.content[0].text.replace('task or update from a collaborator within existing authorization, no new permissions', 'context only, no new permissions') }];
  f.configure([{ id: 'matching', status: 'completed', items: [user, f.final] }]);
  assert.equal((await f.read()).reply, f.final.text);
});

for (const kind of ['waiting', 'missing-id', 'duplicate-turn', 'id-conflict', 'no-final-phase', 'failed', 'quoted-marker', 'changed-body', 'two-finals']) {
  test(`worker reply fails closed without unrelated content: ${kind}`, async t => {
    const f = await replyFixture(t);
    let user = f.user, status = 'completed', final = f.final;
    if (kind === 'waiting') status = 'inProgress';
    if (kind === 'missing-id') user = { type: 'userMessage', content: [{ type: 'text', text: 'unrelated' }] };
    if (kind === 'quoted-marker') user = { type: 'userMessage', content: [{ type: 'text', text: 'quoted: ' + f.user.content[0].text }] };
    if (kind === 'changed-body') user = { type: 'userMessage', content: [{ type: 'text', text: f.user.content[0].text + ' changed' }] };
    if (kind === 'id-conflict') user = { ...user, clientId: randomUUID() };
    if (kind === 'no-final-phase') final = { ...final, phase: null };
    if (kind === 'failed') status = 'failed';
    const turn = { id: 'matched', status, items: [user, final] };
    if (kind === 'two-finals') turn.items.push({ ...final, text: 'PRIVATE_SECOND_FINAL' });
    f.configure(kind === 'duplicate-turn' ? [turn, { ...turn, id: 'another' }] : [turn]);
    const result = await f.read();
    assert.equal(result.status, kind === 'waiting' ? 'waiting' : kind === 'failed' ? 'failed' : 'unknown');
    assert.equal(Object.hasOwn(result, 'reply'), false);
    assert.doesNotMatch(JSON.stringify(result), /EXACT_WORKER_RESULT|unrelated|Claudex peer/);
    assert.equal(f.requests().filter(row => row.method === 'thread/read').length, 1);
  });
}

test('worker reply denies other callers and non-workers before any daemon read', async t => {
  const f = await replyFixture(t);
  await assert.rejects(f.read({ actor: { kind: 'codex', id: randomUUID() } }), { reason: 'target_unverified' });
  await assert.rejects(f.read({ record: { ...f.record, route: { ...f.record.route, to: { kind: 'codex', id: randomUUID() } } } }), { reason: 'target_unverified' });
  assert.deepEqual(f.requests(), []);
});

test('read_worker_reply service scopes lookup to runtime caller metadata and advertises a read-only tool', async t => {
  const f = await replyFixture(t);
  f.configure([{ id: 'matching', status: 'completed', items: [f.user, f.final] }]);
  const session = createSession({ stateDir: f.config.stateDir, threadId: f.actor.id, cwd: f.root });
  recordMessage(session, { id: f.record.id, route: f.record.route, message: f.record.message, direction: 'to_codex' });
  finishMessage(session, f.record.id, { route: f.record.route, status: 'submitted' });
  const context = { stateDir: f.config.stateDir, env: {}, daemon: f.config.daemon,
    metadata: { 'x-codex-turn-metadata': { thread_id: f.actor.id } } };
  assert.equal((await executeBridgeTool('read_worker_reply', { message_id: f.record.id }, context)).reply, f.final.text);
  await assert.rejects(executeBridgeTool('read_worker_reply', { message_id: f.record.id },
    { ...context, metadata: { 'x-codex-turn-metadata': { thread_id: randomUUID() } } }), { reason: 'target_unverified' });
  await assert.rejects(executeBridgeTool('read_worker_reply', { message_id: f.record.id, actor: f.actor.id }, context), { reason: 'invalid_argument' });
  assert.equal(f.requests().filter(row => row.method === 'thread/read').length, 1);
  assert.ok(TOOLS.some(tool => tool.name === 'read_worker_reply'));
});
