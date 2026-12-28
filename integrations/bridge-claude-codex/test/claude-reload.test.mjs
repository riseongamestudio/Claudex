import test from 'node:test';
import assert from 'node:assert/strict';
import { register } from '../hooks/receive.js';

function windowFor(entry, config, restriction) {
  const events = {}, timers = [], actions = [];
  register((name, ...parts) => { events[name] = parts.at(-1); }, config);
  const api = {
    session: { id: async () => 'local-chat' },
    settings: { read: async () => restriction },
    env: { get: async () => entry },
    clock: { after: (_, fn) => { timers.push(fn); return { cancel() {} }; } },
    mcp: {
      connect: async () => ({isConnected:true, server:'local'}),
      call: async (_, __, args) => { actions.push(args.action); return {structuredContent:{}}; }
    }
  };
  const emit = (name, event = {}) => events[name]?.(api, event, async value => value);
  return {emit, timers, actions, api, events};
}

for (const event of ['session.load','session.state']) {
  test('reload in an already open Desktop chat binds once via '+event, async () => {
    const w = windowFor('claude-desktop');
    await w.emit(event, {status:'idle'});
    await w.emit('session.state',{status:'idle'});
    assert.equal(w.timers.length,1);
    await w.timers.shift()();
    assert.deepEqual(w.actions,['take']);
    await w.emit('session.end',{sessionId:'local-chat'});
    const n=w.timers.length;
    await w.emit('session.state',{status:'idle'});
    assert.equal(w.timers.length,n);
  });
}
test('reload preserves disabled, restricted, subagent and noninteractive sessions', async () => {
  for (const w of [windowFor('sdk-cli'), windowFor('claude-desktop',{receiveCodexMessages:false})]) {
    await w.emit('session.load');
    await w.emit('session.state',{status:'idle'});
    assert.equal(w.timers.length,0);
  }
  const blocked=windowFor('claude-desktop',{},'hold');
  await blocked.emit('session.state',{status:'idle',agentId:'agent'});
  assert.equal(blocked.timers.length,0);
  await blocked.emit('session.load');
  await blocked.timers.shift()();
  assert.deepEqual(blocked.actions,[]);
});

const own = 'plugin:bridge-claude-codex:bridge-claude-codex';
function legacyWindow({version='1.2.7+codex.123', after='1.2.15', server=own, builtin=true}={}) {
  const w = windowFor('claude-desktop'), commands = [], calls = [];
  w.api.mcp.connect = async () => ({ isConnected:true, server });
  w.api.mcp.call = async (_, name, args) => {
    calls.push(args.action ?? name);
    return {structuredContent:name==='bridge_doctor' ? {plugin_version:commands.length ? after : version} : {}};
  };
  w.api.command = {list:async()=>[{name:'mcp',source:builtin?'builtin':'plugin'}],run:async command=>{commands.push(command);return {};}};
  const fail = () => w.events['tool.run'](w.api, {}, async()=>({isError:true,text:'delivery unconfirmed'}));
  return {...w,commands,calls,fail};
}
test('legacy session reconnects its own server only once when idle and verifies the loaded version', async () => {
  const w = legacyWindow();
  await w.emit('session.load');
  await w.emit('session.state',{status:'running'});
  await w.timers.shift()();
  assert.deepEqual(w.commands,[]);
  await w.emit('session.state',{status:'idle'});
  await w.timers.shift()();
  await w.timers.shift()();
  assert.deepEqual(w.commands,[{command:'mcp',args:'reconnect '+own}]);
  assert.deepEqual(w.calls,['take','take','bridge_doctor','bridge_doctor','take']);
  assert.equal((await w.fail()).context,undefined);
});
test('legacy refusal preserves outcome and adds the version diagnosis without replay', async () => {
  const w=legacyWindow({after:'1.2.3'});
  await w.emit('session.state',{status:'idle'});
  await w.timers.shift()();
  await w.timers.shift()();
  const result=await w.fail();
  assert.equal(result.text,'delivery unconfirmed');
  assert.match(result.context[0],/1\.2\.7\+codex\.123/);
  assert.equal(w.commands.length,1);
});
test('new launchers, other servers and plugin-defined slash commands never receive reconnect', async () => {
  for (const options of [{server:'other'}, {builtin:false}, {version:'1.2.8'}, {version:'1.2.14'}]) {
    const w=legacyWindow(options);
    await w.emit('session.state',{status:'idle'});
    await w.timers.shift()();
    assert.deepEqual(w.commands,[]);
  }
});
