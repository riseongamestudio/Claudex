import test from 'node:test';
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { idleOwner, olderReceiver, retireVerified } from '../lib/legacy-receiver.mjs';

const entry='C:/example/plugins/bridge-claude-codex/scripts/mcp.mjs';
const line='node '+entry+' --plugin-version=1.2.3+codex.20261212165825218';
const started=Date.UTC(2026,11,16), cutoff=Date.UTC(2026,11,19);
function fixture() {
  const calls=[];
  return { calls, entry, cutoff, sessionFile:'fixture',
    session:{entrypoint:'claude-desktop',kind:'interactive',pid:101,sessionId:randomUUID(),
      procStart:'132450123456789123',status:'idle',statusUpdatedAt:Date.now()-90000},
    address:{pid:101,owner:102,generation:randomUUID()},
    inspectOwner(q){calls.push(q.commit?'stop':'inspect');return {line,started,time:'token'};},
    ledgerIdle:()=>true,recheck:()=>true,drain:async()=>{calls.push('drain');return true;} };
}
test('only a pre-update receiver at the fixed plugin entry can retire', () => {
  assert.equal(olderReceiver(line,entry,started,cutoff),true);
  assert.equal(olderReceiver(line.replace('1.2.3','1.2.17'),entry,started,cutoff),true);
  assert.equal(olderReceiver('node '+entry,entry,started,cutoff),true);
  assert.equal(olderReceiver('node '+entry,entry,cutoff+1,cutoff),false);
  for(const wrong of [line+' --other',line.replace('1.2.3','1.2.18'),line.replace('example','foreign'),line.replace('node ','cmd ')])
    assert.equal(olderReceiver(wrong,entry,started,cutoff),false);
  assert.equal(olderReceiver(line,entry,cutoff+1,cutoff),false); // new server kept the old argv
  assert.equal(olderReceiver(line,entry,started-1e9,cutoff),false);
});
test('busy, recent, non-desktop or changed session never loses its server', async () => {
  for(const patch of [{status:'active'},{statusUpdatedAt:Date.now()},{kind:'background'},{entrypoint:'cli'},{pid:900},{procStart:''}]) {
    const x=fixture();
    Object.assign(x.session,patch);
    assert.equal(idleOwner(x.session,x.address),false);
    assert.equal(await retireVerified(x),false);
    assert.deepEqual(x.calls,[]);
  }
});
test('outgoing send, changed owner, refused intake fence or late work block migration',async()=>{
  for(const patch of [{ledgerIdle:()=>false},{recheck:()=>false},{drain:async()=>false},
     {ledgerIdle:(()=>{let n=0;return ()=>++n<3;})()}]) {
    const x=Object.assign(fixture(),patch);
    assert.equal(await retireVerified(x),false);
    assert.ok(!x.calls.includes('stop'));
  }
});
test('broken candidate or activity during discovery leaves intake and server untouched', async()=>{
  for (const fails of [true,false]) {
    const x=fixture();
    let idle=true;
    x.recheck=()=>idle;
    x.probe=async()=>{idle=fails;return !fails;};
    assert.equal(await retireVerified(x),false);
    assert.deepEqual(x.calls,['inspect']);
  }
});
test('only a proven, quiescent receiver retires once after the intake fence',async()=>{
  const x=fixture();
  assert.equal(await retireVerified(x),true);
  assert.deepEqual(x.calls,['inspect','drain','stop']);
});
