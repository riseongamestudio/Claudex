const fs=require('fs'),assert=require('assert/strict'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(require('path').join(__dirname,'../app/control.js'),'utf8');
const parent='00000000-0000-0000-0000-000000000511',child='00000000-0000-0000-0000-000000000512';
const tick=()=>new Promise(resolve=>setTimeout(resolve,25));
async function run(mode){
 const dom=new JSDOM('<body><div class="topbar"></div><section id="readonly-detail"></section></body>',{url:'http://127.0.0.1:8765',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window;
 try{
  w.matchMedia=()=>({matches:false});w.HTMLElement.prototype.scrollIntoView=()=>{};
  const posts=[];let release,owned=false;const gate=new Promise(resolve=>release=resolve);
  w.fetch=async(url,options={})=>{let data={version:owned?2:1,threads:owned?[{id:child,title:'Snapshot agent',status:'running',messages:[]}]:[],pending:[]};
   if(url.endsWith('/status'))data={local:true,authenticated:true,csrf:'fixture'};
   else if(url.includes('/external/capabilities'))data={thread_id:child,target_agent_id:child,transport:'desktop-agent-parent',can_send:true,can_interrupt:false,can_respond:false,can_request_agent_interrupt:mode!=='unsupported',parent_thread_id:parent};
   else if(options.body){posts.push({url,body:JSON.parse(options.body)});await gate;if(mode==='transport-uncertain')throw new TypeError('Connection lost after dispatch');data={accepted:true,transport:'desktop-agent-parent',parent_thread_id:parent,target_agent_id:child,agent_operation:'interrupt',parent_admission_only:mode!=='bad-receipt'};}
   return{ok:true,json:async()=>data};};
  w.eval(source);await tick();w.monitorControl.embed(w.document.getElementById('readonly-detail'),child);await tick();
  const d=w.document,input=d.querySelector('.control-composer textarea'),stopState=()=>w.monitorControl.agentStopState();
  assert(!stopState().available,'Idle/unknown agent cannot show Stop request');input.value='Keep this draft';input.dispatchEvent(new w.Event('input'));
  if(mode==='owned-snapshot'){owned=true;await new Promise(resolve=>setTimeout(resolve,1100));}
  w.monitorControl.observeThreadState(child,'running');assert(!d.querySelector('.control-stop')&&d.querySelector('.control-composer [type=submit]').dataset.action!=='stop');
  if(mode==='unsupported'){assert(!stopState().available);assert.equal(posts.length,0);return;}
  assert(stopState().available);assert(!d.querySelector('.control-parent-stop'));void w.monitorControl.requestAgentStop();void w.monitorControl.requestAgentStop();await tick();
  assert.equal(posts.length,1);assert.equal(posts[0].url,'/api/control/external/action');
  assert.equal(posts[0].body.action,'send');assert.equal(posts[0].body.agent_operation,'interrupt');
  assert.equal(posts[0].body.thread_id,child);assert.equal(posts[0].body.expected_parent_thread_id,parent);assert.equal(posts[0].body.expected_agent_thread_id,child);
  assert.equal(posts[0].body.transport,'desktop-agent-parent');assert(!posts[0].body.attachments&&!posts[0].body.images);
  release();await tick();await tick();const bubble=d.querySelector('.control-outgoing');
  assert.equal(input.value,'Keep this draft','Stop request cannot consume user message draft');
  const unknown=['bad-receipt','transport-uncertain'].includes(mode);
  assert.equal(bubble.dataset.deliveryState,unknown?'uncertain':'routed');
  assert.equal(input.disabled,false,'Settled stop-request transport must not retain the ordinary composer lock');
  if(mode==='ready'||mode==='owned-snapshot'){assert(bubble.textContent.includes('chưa xác nhận agent đã dừng'));assert(!bubble.textContent.includes('Desktop đã nhận'));}
  assert(stopState().disabled,'Parent admission/uncertainty does not permit repeated stop clicks');void w.monitorControl.requestAgentStop();await tick();assert.equal(posts.length,1);
  if(unknown){w.monitorControl.observeThreadState(child,'idle');assert(!stopState().available);assert.equal(input.disabled,false,'Observed idle cannot leave a completed stop POST blocking ordinary input');assert.equal(input.value,'Keep this draft');w.monitorControl.observeThreadState(child,'running');assert(stopState().disabled,'The stop-specific uncertainty guard remains after the ordinary input lock is released');void w.monitorControl.requestAgentStop();await tick();assert.equal(posts.length,1,'No replay of uncertain stop');}
 }finally{dom.window.close();}
}
(async()=>{for(const mode of ['ready','bad-receipt','transport-uncertain','unsupported','owned-snapshot'])await run(mode);console.log('PASS parent Stop request UI: running-only exact parent route, preserved draft, settled/uncertain transport releases ordinary composer, stop-specific no replay persists across idle/running');})().catch(error=>{console.error(error);process.exitCode=1;});
