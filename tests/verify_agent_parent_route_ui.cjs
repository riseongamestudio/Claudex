const fs=require('fs'),assert=require('assert/strict'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(require('path').join(__dirname,'../app/control.js'),'utf8');
const root='00000000-0000-0000-0000-000000000111',child='00000000-0000-0000-0000-000000000112',unrelated='00000000-0000-0000-0000-000000000113';
const tick=()=>new Promise(resolve=>setTimeout(resolve,20));
async function run(tampered=false){
 const dom=new JSDOM('<body><div class="topbar"></div><section id="readonly-detail"></section></body>',{url:'http://127.0.0.1:8765',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window;
 try{
  w.matchMedia=()=>({matches:false});w.HTMLElement.prototype.scrollIntoView=()=>{};
  const posts=[],opened=[];let release;const gate=new Promise(resolve=>release=resolve);
  w.chatShell={choose:id=>opened.push(id)};
  w.fetch=async(url,options={})=>{
   let data={version:1,threads:[],pending:[]};
   if(url.endsWith('/status'))data={local:true,authenticated:true,csrf:'fixture'};
   else if(url.includes('/external/capabilities'))data={thread_id:child,transport:'desktop-agent-parent',source:'subagent',can_send:true,can_interrupt:false,can_send_images:false,can_upload_files:false,parent_thread_id:root,parent_title:'Owning parent',reason:'Yêu cầu được gửi tới chat cha để chuyển cho agent'};
   else if(options.body){posts.push({url,body:JSON.parse(options.body)});await gate;data={accepted:true,transport:'desktop-agent-parent',parent_thread_id:tampered?unrelated:root,target_agent_id:child};}
   return{ok:true,json:async()=>data};
  };
  w.eval(source);await tick();w.monitorControl.embed(w.document.getElementById('readonly-detail'),child);await tick();
  const d=w.document,form=d.querySelector('.control-composer'),input=form.querySelector('textarea'),send=form.querySelector('[type=submit]');
  assert(send.getAttribute('aria-label').includes('Gửi qua chat cha'));assert(input.placeholder.includes('Yêu cầu cho agent'));
  const routeNote=d.querySelector('.control-agent-parent-route');assert.equal(routeNote.textContent,'Qua Cockdex');assert(routeNote.querySelector('a').title.includes('Owning parent'));assert.equal(routeNote.querySelector('a').getAttribute('href'),'#s='+root);assert(!routeNote.querySelector('p,button'));assert(!routeNote.classList.contains('control-empty'));
  assert(form.querySelector('.control-attach').disabled&&form.querySelector('.control-file-attach').disabled);
  assert(form.querySelector('.control-file-attach').title.includes('chưa sẵn sàng'));
  w.monitorControl.observeThreadState(child,'running');assert(!form.querySelector('.control-stop')&&form.querySelector('[type=submit]').dataset.action!=='stop','native v2 agent never exposes direct Stop');
  input.value='Literal text for selected agent';form.dispatchEvent(new w.Event('submit',{cancelable:true,bubbles:true}));await tick();
  assert.equal(posts.length,1);assert.equal(posts[0].url,'/api/control/external/action');assert.equal(posts[0].body.transport,'desktop-agent-parent');assert.equal(posts[0].body.thread_id,child);assert(!('parent_thread_id' in posts[0].body),'client never supplies the authoritative parent route');
  assert.equal(posts[0].body.expected_parent_thread_id,root);assert.equal(posts[0].body.expected_agent_thread_id,child);
  assert(d.querySelector('.control-outgoing').textContent.includes('Đang gửi yêu cầu tới chat cha'));
  release();await tick();await tick();
  const outgoing=d.querySelector('.control-outgoing');
  if(tampered){assert.equal(outgoing.dataset.deliveryState,'uncertain');assert.equal(input.value,'Literal text for selected agent');assert(send.disabled);assert(!outgoing.textContent.includes('Đã gửi yêu cầu tới chat cha'));}
  else{
   assert.equal(outgoing.dataset.deliveryState,'routed');assert(outgoing.textContent.includes('Đã gửi yêu cầu tới chat cha'));assert(!outgoing.textContent.includes('Desktop đã nhận'));assert.equal(input.value,'');
   w.monitorControl.observeMessages(child,[{kind:'user',sequence:1,text:'Literal text for selected agent'}]);assert.equal(d.querySelector('.control-outgoing'),outgoing,'a matching child message cannot erase a parent-only receipt');
   const link=outgoing.querySelector('a');assert.equal(link.getAttribute('href'),'#s='+root);link.click();assert.deepEqual(opened,[root]);
  }
 }finally{dom.window.close();}
}
(async()=>{await run();await run(true);console.log('PASS agent-parent UI: explicit routed composer, attachments/Stop gated, parent-only receipt persists, exact parent link, malformed receipt uncertain/no replay');})().catch(error=>{console.error(error);process.exitCode=1;});
