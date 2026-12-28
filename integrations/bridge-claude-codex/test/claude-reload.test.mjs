import test from 'node:test';
import assert from 'node:assert/strict';
import { register } from '../hooks/receive.js';

function windowFor(entry, config, restriction) {
  const events = {}, timers = [], actions = [];
  register((name, fn) => { events[name] = fn; }, config);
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
  return {emit, timers, actions};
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
