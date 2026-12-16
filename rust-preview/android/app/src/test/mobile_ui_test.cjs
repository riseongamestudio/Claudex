const {JSDOM}=require('jsdom');
const fs=require('node:fs'),assert=require('node:assert/strict');
const path=require('node:path');
const html=fs.readFileSync(path.join(__dirname,'../main/assets/index.html'),'utf8');
const tick=()=>new Promise(r=>setTimeout(r,20));
async function boot(options={}){
 const calls=[],ledger=options.ledger||{},drafts=options.drafts||{};let addr='fake:48126',mode='accept';
 const dom=new JSDOM(html,{url:'https://cockdex.invalid/',runScripts:'dangerously',pretendToBeVisual:true,beforeParse(w){
  let n=0;w.Cockdex={address:()=>addr,operation:()=>`00000000-0000-4000-8000-${String(++n).padStart(12,'0')}`,pendingOperations:()=>JSON.stringify(ledger),draft:t=>drafts[t]||'',saveDraft:(t,v)=>drafts[t]=v,resolveOperation:(id,clear)=>{if(clear&&ledger[id])delete drafts[ledger[id].thread];delete ledger[id]},compact:()=>{},request:(seq,json)=>{
   const q=JSON.parse(json);calls.push(q);if(['send','stop','goal','compact','configure','agent_send','agent_stop'].includes(q.action))ledger[q.operation]={thread:q.thread,action:q.action,text:q.text||''};
   let r={};if(q.action==='list'||q.action==='pair')r={chats:[{id:'thread-A',name:'Chat A',updated:1},{id:'thread-B',name:'Chat B',updated:2}]};
   if(q.action==='state')r={epoch:'epoch1',status:'idle',model:'test',effort:'high',goal:null,pending:null};
   if(q.action==='history')r={messages:[{pos:1,who:'Codex',at:'now',text:options.text||'**Đã xong**',files:[],images:false}],more:false};
   if(['send','agent_send','agent_stop'].includes(q.action))r=mode==='accept'?{receipt:'accepted'}:{error:'lost',timeout:true};
   if(q.action==='receipt')r={receipt:mode==='accept'?'accepted':'uncertain'};
   if(q.action==='upload')r={offset:q.offset+Buffer.from(q.data,'base64').length,upload:q.upload,final:q.final};
   if(q.action==='metrics')r={hours:39,week:800,speed:22,active:['Chat A']};
   if(q.action==='detail')r={title:'Lệnh',detail:'echo test',output:'safe <script>bad()</script>'};
   if(options.handler){const custom=options.handler(q,r);if(custom!==undefined)r=custom;}
   w.setTimeout(()=>w.receive(seq,JSON.stringify(r)),options.delay?.(q)||0);
  }};
 }});await tick();const w=dom.window;
 return {w,calls,ledger,drafts,mode:v=>mode=v,close:()=>w.close(),open:async id=>{await w.eval(`openChat(all.find(c=>c.id==='${id}'))`);await tick()},type:async text=>{const d=w.document.querySelector('#draft');d.value=text;d.dispatchEvent(new w.Event('input'));await tick()}};
}
(async()=>{
 let t=await boot();await t.open('thread-A');await t.type('dòng một\ndòng hai');
 t.w.document.querySelector('#draft').dispatchEvent(new t.w.CompositionEvent('compositionstart'));
 t.w.document.querySelector('#send').click();await tick();assert.equal(t.calls.filter(c=>c.action==='send').length,0,'IME composition cannot send');
 t.w.document.querySelector('#draft').dispatchEvent(new t.w.KeyboardEvent('keydown',{key:'Enter',bubbles:true}));await tick();assert.equal(t.calls.filter(c=>c.action==='send').length,0,'Enter cannot dispatch');
 t.w.document.querySelector('#draft').dispatchEvent(new t.w.CompositionEvent('compositionend'));
 t.w.document.querySelector('#send').click();t.w.document.querySelector('#send').click();await tick();await tick();assert.equal(t.calls.filter(c=>c.action==='send').length,1,'double tap sends once');assert.equal(t.calls.find(c=>c.action==='send').text,'dòng một\ndòng hai');assert.equal(Object.keys(t.ledger).length,0);assert.equal(t.drafts['thread-A'],undefined);t.close();
 t=await boot();await t.open('thread-A');await t.type('nội dung chưa rõ');t.mode('uncertain');await t.w.eval("act('send',{text:draft.value})");assert.equal(t.calls.filter(c=>c.action==='send').length,1);assert.equal(Object.keys(t.ledger).length,1);assert.equal(t.w.document.querySelector('#send').disabled,true);const ledger=JSON.parse(JSON.stringify(t.ledger)),drafts={...t.drafts};t.close();
 t=await boot({ledger,drafts});t.mode('uncertain');await t.open('thread-A');assert.equal(t.calls.filter(c=>c.action==='send').length,0,'relaunch never replays');assert.equal(t.w.document.querySelector('#draft').value,'nội dung chưa rõ');t.mode('accept');await t.w.eval("reconcile('thread-A')");assert.equal(Object.keys(t.ledger).length,0);assert.equal(t.w.document.querySelector('#draft').value,'');t.close();
 t=await boot({text:'# Tiêu đề\n\n| A | B |\n| --- | --- |\n| x | **y** |\n\n<script>window.pwned=1</script>\n\n```js\nconst x = 1;\n```'});await t.open('thread-A');assert.equal(t.w.document.querySelectorAll('#stream table').length,1);assert.equal(t.w.document.querySelector('#stream table b').textContent,'y');assert.equal(t.w.pwned,undefined,'raw HTML never executes');assert.equal(t.w.document.querySelectorAll('#stream script').length,0);assert.equal(t.w.document.querySelector('#stream pre code').textContent,'const x = 1;');
 const blob=new t.w.File([new Uint8Array(800000)],'large.txt',{type:'text/plain'});t.w.testFile=blob;t.w.eval('addFiles([window.testFile])');await t.type('tệp thử');await t.w.eval("act('send',{text:draft.value})");const chunks=t.calls.filter(c=>c.action==='upload');assert.equal(chunks.length,2);assert.equal(chunks[0].offset,0);assert.equal(chunks[1].offset,768*1024);assert.equal(chunks[1].final,true);assert.equal(t.calls.filter(c=>c.action==='send').length,1);assert.equal(t.calls.find(c=>c.action==='send').files[0].name,'large.txt');t.close();
 // Late history/state from A must never replace the currently selected B.
 t=await boot({delay:q=>q.thread==='thread-A'?100:0,handler:(q,r)=>q.action==='history'?{messages:[{pos:1,who:'Codex',at:'now',text:q.thread,files:[]}],more:false}:undefined});t.w.eval("openChat(all[0])");await tick();await t.open('thread-B');await new Promise(r=>setTimeout(r,140));assert.equal(t.w.document.querySelector('strong').textContent,'Chat B');assert.match(t.w.document.querySelector('#stream').textContent,/thread-B/);assert.doesNotMatch(t.w.document.querySelector('#stream').textContent,/thread-A/);t.close();
 t=await boot({handler:(q)=>q.action==='agents'?{rows:[{id:'child-A',name:'Agent A',note:'Nguồn riêng',running:true}]}:undefined});await t.open('thread-A');await t.type('bản nháp cha');await t.w.eval("sessionSheet('agents')");assert.match(t.w.document.querySelector('#sheet').textContent,/Agent A/);t.w.eval("agentMessage({id:'child-A',name:'Agent A'},'thread-A')");t.w.document.querySelector('#sheet textarea').value='tin riêng';[...t.w.document.querySelectorAll('#sheet button')].find(b=>b.textContent==='Gửi cho agent').click();await tick();await tick();assert.equal(t.calls.find(c=>c.action==='agent_send').agent,'child-A');assert.equal(t.calls.find(c=>c.action==='agent_send').thread,'thread-A');assert.equal(t.drafts['thread-A'],'bản nháp cha','agent message preserves parent draft');t.close();
 t=await boot({handler:q=>q.action==='send'?{error:'transport without structured status'}:q.action==='receipt'?{receipt:null}:undefined});await t.open('thread-A');await t.type('không được tự gửi lại');await t.w.eval("act('send',{text:draft.value})");assert.equal(Object.keys(t.ledger).length,1,'plain transport error plus null receipt remains uncertain');t.close();
 t=await boot({handler:q=>q.action==='send'?{error:'validation rejected',rejected:true}:q.action==='receipt'?{receipt:null}:undefined});await t.open('thread-A');await t.type('giữ bản nháp');await t.w.eval("act('send',{text:draft.value})");assert.equal(Object.keys(t.ledger).length,0,'explicit host rejection can clear pending marker');assert.equal(t.drafts['thread-A'],'giữ bản nháp');t.close();
 let receiptCalls=0;t=await boot({handler:q=>q.action==='send'?{error:'lost response'}:q.action==='receipt'?(++receiptCalls===1?{receipt:'accepted'}:{error:'next read failed'}):undefined});await t.open('thread-A');await t.type('biên nhận đã xác nhận');await t.w.eval("act('send',{text:draft.value})");assert.equal(Object.keys(t.ledger).length,0,'known accepted receipt is final without another network round trip');assert.equal(receiptCalls,1);t.close();
 console.log('PASS: IME/Enter, double tap, durable uncertain receipt/no replay, accepted draft cleanup, safe Markdown/table/code, chunked file send, stale polling isolation, explicit rejection vs ambiguous null receipt, agent target/parent draft isolation');
})().catch(e=>{console.error(e);process.exit(1)});
