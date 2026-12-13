const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const code=fs.readFileSync(path.join(__dirname,'../app/chat-controls.js'),'utf8');
const A='00000000-0000-0000-0000-000000000036',B='00000000-0000-0000-0000-000000000037';
const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
async function fixture({mode='accepted',provider='provider-a',statePatch={},tiers,available=true}={}){
 const dom=new JSDOM('<div id="host"></div>',{url:'http://fixture.invalid',runScripts:'outside-only'});
 const w=dom.window,d=w.document,actions=[];
 let id=A;
 const state={epoch:'owner-a',model:'model-a',model_provider:'provider-a',status:{type:'active'},observed:{},...statePatch};
 const row={model:'model-a',name:'Native A',efforts:[{value:'low'}],default_service_tier:'metadata-only',
  service_tiers:tiers??[{id:'latency-X',name:'Faster',description:'Native <b>description</b>'},{id:'null',name:'Literal null ID',description:''}]};
 async function request(route,body){
  const identity={thread_id:body.thread_id,epoch:state.epoch};
  if(route.endsWith('/read'))return structuredClone({...state,...identity});
  if(route.endsWith('/commands'))return{...identity,commands:[{name:'fast',category:'ui',ui:'fast',available,reason:'Owner denied'}]};
  if(route.endsWith('/models'))return structuredClone({...identity,model_provider:provider,models:[row]});
  assert(route.endsWith('/action'));actions.push(structuredClone(body));
  if(mode==='lost')throw new Error('Lost reply');
  if(mode==='accepted')state.service_tier=body.service_tier;
  return{...identity,state:mode,operation_id:body.operation_id,error:mode==='rejected'?'Rejected by owner':''};
 }
 w.eval(code);
 const api=w.CockdexChatControls.mount({host:d.querySelector('#host'),getThreadId:()=>id,request});
 await api.select(id);
 const form=()=>d.querySelector('.cc-tier-form'),radios=()=>[...form().querySelectorAll('input[type=radio]')];
 const submit=async(target=form())=>{target.dispatchEvent(new w.Event('submit',{cancelable:true,bubbles:true}));await tick();};
 return{api,d,actions,state,form,radios,submit,switchThread:async()=>{id=B;await api.select(id);},dispose(){api.dispose();w.close();}};
}
async function check(options,test){const f=await fixture(options);try{await test(f);}finally{f.dispose();}}
(async()=>{
 await check({},async f=>{
  await assert.rejects(f.api.intercept('/fast on'),/danh sách/);
  await f.api.intercept('/fast');
  assert.equal(f.actions.length,0);assert.equal(f.radios().length,3);
  assert(!f.form().querySelector('b'));assert(f.form().textContent.includes('Native <b>description</b>'));
  assert(!f.radios().some(r=>r.checked));assert(f.form().querySelector('button').disabled);
  assert(f.form().textContent.includes('metadata-only'));
  await f.submit();assert.equal(f.actions.length,0);
  f.radios()[1].click();assert.equal(f.actions.length,0);
  await f.api.refresh(); // Session status refreshes may replace objects without changing the choices.
  await Promise.all([f.submit(),f.submit()]);
  assert.equal(f.actions.length,1);const body=f.actions[0];assert.match(body.operation_id,/^[0-9a-f-]{36}$/);
  assert.deepEqual(body,{thread_id:A,epoch:'owner-a',operation_id:body.operation_id,user_action:true,action:'configure',service_tier:'latency-X',tier_model:'model-a',tier_model_provider:'provider-a'});
  assert(!f.form().closest('dialog').open);
  await f.api.intercept('/fast');assert(f.radios()[1].checked);assert(f.form().querySelector('button').disabled);
  f.radios()[2].click();await f.submit();assert.equal(f.actions[1].service_tier,'null');
  await f.api.intercept('/fast');f.radios()[0].click();await f.submit();assert.equal(f.actions[2].service_tier,null);
  await f.api.intercept('/fast');assert(f.radios()[0].checked);assert(f.form().querySelector('button').disabled);
 });
 await check({tiers:[],statePatch:{service_tier:'legacy'}},async f=>{
  await f.api.intercept('/fast');assert.equal(f.radios().length,1);assert(f.form().textContent.includes('legacy'));
  f.radios()[0].click();await f.submit();assert.equal(f.actions[0].service_tier,null);
 });
 await check({statePatch:{observed:{settings:{model:'model-a',modelProvider:'provider-a',serviceTier:'latency-X'}}}},async f=>{
  await f.api.intercept('/fast');assert(f.form().textContent.includes('Ghi nhận gần nhất · Faster'));assert(!f.radios().some(r=>r.checked));
  f.radios()[1].click();f.state.epoch='other';await f.api.refresh();await f.submit();assert.equal(f.actions.length,0);
  await f.api.intercept('/fast');const form=f.form();f.radios()[1].click();await f.switchThread();await f.submit(form);assert.equal(f.actions.length,0);
 });
 for(const options of [{provider:'other'},{available:false},{tiers:[{id:'x',name:'Foo',description:''},{id:'x',name:'Bar',description:''}]}]){
  await check(options,async f=>{await assert.rejects(f.api.intercept('/fast'));assert(!f.form());assert.equal(f.actions.length,0);});
 }
 await check({mode:'lost'},async f=>{
  await f.api.intercept('/fast');f.radios()[1].click();await f.submit();await f.submit();
  assert.equal(f.actions.length,1);assert(f.form().querySelector('fieldset').disabled);assert(f.form().textContent.includes('Lost reply'));
 });
 console.log('PASS /fast catalog picker: native tiers, explicit clear, context fencing, no guessed defaults, no uncertain replay');
})().catch(error=>{console.error(error);process.exitCode=1;});
