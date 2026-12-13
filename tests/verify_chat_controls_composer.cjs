/** Real production composer + native module; offline fetch receipts only. */
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const app=path.join(__dirname,'../app'),id='00000000-0000-0000-0000-000000000001',tick=()=>new Promise(resolve=>setTimeout(resolve,0));
async function fixture(mounted){
 const dom=new JSDOM('<body><div class="topbar"></div><div id="host"></div></body>',{url:'http://127.0.0.1:8765/',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window,calls=[];
 w.matchMedia=()=>({matches:true});w.HTMLElement.prototype.scrollIntoView=()=>{};
 const state={version:1,threads:[{id,title:'Integrated controls',status:'idle',messages:[]}],pending:[]};
 w.fetch=async(url,options={})=>{const route=new URL(url,w.location).pathname,body=options.body?JSON.parse(options.body):null;calls.push({route,body,csrf:options.headers?.['X-Monitor-CSRF']});let result={accepted:true};
  if(route.endsWith('/status'))result={local:true,authenticated:true,csrf:'fixture'};
  else if(route.endsWith('/state'))result=state;
  else if(route.endsWith('/chat-controls/read'))result={thread_id:id,epoch:'owner-1',status:{type:'idle'},model:'native-a',effort:'low',goal:null};
  else if(route.endsWith('/chat-controls/models'))result={thread_id:id,epoch:'owner-1',models:[{model:'native-a',efforts:[{value:'low'}]}]};
  else if(route.endsWith('/chat-controls/action'))result={...body,state:'accepted'};
  return{ok:true,json:async()=>result};};
 if(mounted)w.eval(fs.readFileSync(path.join(app,'chat-controls.js'),'utf8'));
 w.eval(fs.readFileSync(path.join(app,'control.js'),'utf8'));await tick();await tick();w.monitorControl.embed(w.document.getElementById('host'),id);await tick();await tick();
 const input=w.document.querySelector('.control-composer textarea'),form=input.closest('form');
 return {dom,w,calls,input,form,async send(text){input.value=text;form.dispatchEvent(new w.Event('submit',{bubbles:true,cancelable:true}));await tick();await tick();},close(){dom.window.close();}};
}
(async()=>{
 const f=await fixture(true);try{
  const goal=f.w.document.querySelector('.cc-goal-form');assert(goal);assert.equal(goal.parentElement.closest('.control-composer'),null,'Goal form is a sibling surface, never nested in composer');
  await f.send('/compact');assert.equal(f.calls.filter(c=>c.body?.action==='send').length,0);
  const native=f.calls.filter(c=>c.route.includes('chat-controls'));assert(native.some(c=>c.route==='/api/control/chat-controls/action'));assert(native.every(c=>/^\/api\/control\/chat-controls\/(read|models|action)$/.test(c.route)),'Adapter strips absolute API prefix exactly once');assert(native.every(c=>c.csrf==='fixture'));
  const action=native.find(c=>c.body.action==='compact');assert.equal(action.body.thread_id,id);assert.equal(action.body.epoch,'owner-1');assert.equal(action.body.user_action,true);assert.equal(f.input.value,'');
  await f.send('/unsupported');assert.equal(f.input.value,'/unsupported');assert.equal(f.calls.filter(c=>c.body?.action==='send').length,0,'Unknown slash never falls through');
 }finally{f.close();}
 const g=await fixture(false);try{
  for(const slash of ['/compact','/goal Keep draft','/unsupported']){await g.send(slash);assert.equal(g.input.value,slash);}
  assert.equal(g.calls.filter(c=>c.body?.action==='send').length,0,'Missing module never sends slash as ordinary chat');assert([...g.w.document.querySelectorAll('.control-state')].some(n=>n.textContent.includes('chưa tải được')));
  await g.send('Ordinary chat remains available');assert.equal(g.calls.filter(c=>c.body?.action==='send').length,1);assert.equal(g.input.value,'');
 }finally{g.close();}
 console.log('PASS integrated chat-controls composer: exact authenticated path adapter, sibling goal form, slash no-fallback with module present/absent, draft retention and ordinary chat');
})().catch(error=>{console.error(error);process.exitCode=1;});
