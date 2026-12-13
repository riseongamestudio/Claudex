/** Actual shared renderer in the owned controller path; offline, no sends. */
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const app=path.join(__dirname,'../app/'),id='00000000-0000-0000-0000-000000000801',sender='00000000-0000-0000-0000-000000000802',target='00000000-0000-0000-0000-000000000803';
const dom=new JSDOM(fs.readFileSync(app+'index.html','utf8'),{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window,d=w.document;
const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
(async()=>{try{
 w.scrollTo=()=>{};w.matchMedia=()=>({matches:true});w.HTMLElement.prototype.scrollIntoView=()=>{};w.eval('startMonitor=function(){};');
 const realTimeout=w.setTimeout.bind(w);w.setTimeout=(fn,ms,...args)=>[1000,5000].includes(ms)?999999:realTimeout(fn,ms,...args);
 const calls=[],chosen=[];let state={version:1,threads:[{id,title:'Typed messages',status:'running',messages:[
  {id:'native',role:'collaborator',text:'Message Type: MESSAGE\nTask name: /root\nSender: /root/review\nPayload:\n'+'Visible report '.repeat(50),message_source:'native_agent',agent_author:'/root/review',agent_recipient:'/root',source_thread_id:sender,agent_uuid_provenance:'native_ancestry'},
  {id:'outgoing',role:'collaborator',text:'Send result',direction:'outgoing',message_source:'desktop_send',target_thread_id:target,target_title:'Recipient',delivery_state:'accepted'},
  {id:'timer',role:'user',text:'Reminder',automation:{kind:'heartbeat',phase:'request'}},
  {id:'stream',role:'assistant',text:'Streaming'}
 ]}],pending:[]};
 w.fetch=async(url,options={})=>{calls.push({url,method:options.method});return{ok:true,json:async()=>url.endsWith('/status')?{local:true,authenticated:true,csrf:'fixture'}:structuredClone(state)};};
 w.chatShell={choose:id=>chosen.push(id)};w.eval(fs.readFileSync(app+'control.js','utf8'));await tick();await tick();
 const host=d.createElement('section');d.body.append(host);w.monitorControl.embed(host,id);await tick();await tick();
 const message=name=>host.querySelector('[data-message="'+name+'"]');
 const native=message('native'),body=native.querySelector('.chat-collaborator-body');assert(native.querySelector('.chat-prompt'));assert(body.textContent.startsWith('Visible report'));assert(!body.textContent.includes('Task name:'));
 native.querySelector('.chat-collaborator-link').click();assert.equal(chosen.at(-1),sender);native.querySelector('.more-button').click();assert(!body.classList.contains('collaborator-clamped'));
 assert(message('outgoing').querySelector('.chat-outgoing'));assert.equal(message('outgoing').querySelector('.chat-collaborator-delivery').textContent,'Đã tiếp nhận');message('outgoing').querySelector('a').click();assert.equal(chosen.at(-1),target);
 assert(message('timer').querySelector('.chat-prompt.chat-automation'));assert(!message('stream').querySelector('.chat-prompt'));
 const stream=message('stream'),streamText=stream.firstChild;state.version++;state.threads[0].messages.at(-1).text+=' appended';d.dispatchEvent(new w.Event('visibilitychange'));await tick();await tick();
 assert.equal(message('native'),native);assert.equal(native.querySelector('.chat-collaborator-body'),body,'unchanged polling retains expanded body and handler');assert(!body.classList.contains('collaborator-clamped'));assert.equal(message('stream'),stream);assert.equal(stream.firstChild,streamText,'ordinary streaming text keeps its append-only path');assert.equal(stream.textContent,'Streaming appended');
 state.version++;delete state.threads[0].messages[0].agent_uuid_provenance;delete state.threads[0].messages[0].source_thread_id;delete state.threads[0].messages[1].target_thread_id;delete state.threads[0].messages[1].delivery_state;d.dispatchEvent(new w.Event('visibilitychange'));await tick();await tick();
 assert(!message('native').querySelector('a'));assert(!message('outgoing').querySelector('a,.chat-collaborator-delivery'),'metadata withdrawal updates the retained wrapper');
 assert(calls.every(call=>call.method!=='POST'),'rendering never sends or answers');
 console.log('PASS owned controller typed collaborator/timer shared rendering, verified links, folds, metadata withdrawal, stable polls and untouched assistant streaming');
}finally{dom.window.close();}})().catch(error=>{console.error(error);process.exitCode=1;});
