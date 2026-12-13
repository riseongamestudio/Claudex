/** Real shell/controller factories: UI commands, one toolbar search, owned history view. */
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const app=path.join(__dirname,'../app/'),id='00000000-0000-0000-0000-000000000921',other='00000000-0000-0000-0000-000000000922';
const tick=()=>new Promise(r=>setTimeout(r,30));
(async()=>{const dom=new JSDOM(fs.readFileSync(app+'index.html','utf8'),{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window;try{
 w.scrollTo=()=>{};w.matchMedia=()=>Object.assign(new w.EventTarget(),{matches:false});w.HTMLElement.prototype.scrollIntoView=()=>{};
 let state={version:1,threads:[{id,title:'Fixture tools',status:'idle',messages:[{id:'live',role:'assistant',text:'Live current text'}]}],pending:[]};const writes=[],jumps=[];
 const native={thread_id:id,epoch:'fixture',status:{type:'idle'},model:'native-a',effort:'low',goal:null,observed:{}};
 w.fetch=async(url,options={})=>{const p=new URL(url,w.location),body=options.body?JSON.parse(options.body):null;let value={};
  if(p.pathname.endsWith('/status'))value={local:true,authenticated:true,csrf:'fixture'};
  else if(p.pathname.includes('/state'))value=state;
  else if(p.pathname.endsWith('/chat-controls/read'))value=native;
  else if(p.pathname.endsWith('/chat-controls/models'))value={thread_id:id,epoch:'fixture',models:[{model:'native-a',efforts:[{value:'low'}]}]};
  else if(p.pathname.endsWith('/chat-controls/commands'))value={thread_id:id,epoch:'fixture',commands:[]};
  else if(p.pathname.endsWith('/agents'))value={thread_id:id,agents:[]};
  else if(p.pathname==='/api/chat-search')value={id,history_version:'v1',entries_seen:20,matches:[{sequence:11,kind:'assistant',text:'Old fixture match',source_match_start:4,source_match_end:11}],offset:0,total:1};
  else if(p.pathname.endsWith('/action')){writes.push({path:p.pathname,body});value=body.action==='resume_interrupted'?{operation_id:body.operation_id,thread_id:id,epoch:'fixture',state:'accepted',native:{turn:{id:'continued-turn',status:'inProgress'}}}:{accepted:true};if(body.action==='resume_interrupted'){native.status={type:'active'};native.resume={available:false,reason:'active'};}}
  return{ok:true,json:async()=>structuredClone(value)};
 };
 w.eval('startMonitor=function(){applyView();readHash();};refresh=async()=>{};');
 for(const file of ['command-palette.js','chat-search.js','chat-controls.js','control.js','view-options.js','chat-shell.js'])w.eval(fs.readFileSync(app+file,'utf8'));
 await tick();w.chatShell.update({now:Date.now()/1000,accounts:[],sessions:[{id,title:'Fixture tools',cwd:'D:/Fixture',status:'idle',last_activity:Date.now()/1000}]});w.chatShell.choose(id);await tick();await tick();
 const d=w.document,input=d.querySelector('#controlled-detail .control-composer textarea');assert(input);
 assert.equal(d.querySelectorAll('.chat-search-toggle').length,1);assert(d.querySelector('.topbar-actions>.chat-search-toggle'),'search belongs to the existing chat toolbar');
 const copied=[],saved=[];
 Object.defineProperty(w.navigator,'clipboard',{value:{writeText:async value=>copied.push(value)}});
 w.showSaveFilePicker=async()=>({createWritable:async()=>({write:async value=>saved.push(value),close:async()=>{}})});
 async function openTextCommand(name){
  input.value='/'+name;input.dispatchEvent(new w.Event('input',{bubbles:true}));await tick();await tick();
  const row=[...d.querySelectorAll('.command-palette-list button')].find(b=>b.querySelector('strong').textContent==='/'+name);
  assert(row&&!row.disabled);row.click();await tick();await tick();
  const panel=d.querySelector('.cc-transcript[open]');assert(panel);return panel;
 }
 const preview=await openTextCommand('copy');
 assert.equal(preview.querySelector('textarea').value,'Live current text');assert.deepEqual(copied,[]);
 preview.querySelector('button').click();await tick();assert.deepEqual(copied,['Live current text']);
 preview.querySelector('button:last-child').click();assert(!d.querySelector('.cc-transcript'));
 state.threads[0].messages.push({id:'tool',role:'tool',text:'private output'},{id:'test-user',role:'user',text:'User message'},{id:'test-agent',role:'assistant',kind:'collaborator',text:'Peer event'});
 state.version++;d.dispatchEvent(new w.Event('visibilitychange'));await tick();
 const download=await openTextCommand('export');assert.deepEqual(saved,[]);
 download.querySelector('button').click();await tick();
 assert.deepEqual(saved,['## Codex\n\nLive current text\n\n## Bạn\n\nUser message']);
 download.dispatchEvent(new w.MouseEvent('click',{clientX:500}));assert(!d.querySelector('.cc-transcript'));
 state.threads[0].messages.splice(1);state.version++;d.dispatchEvent(new w.Event('visibilitychange'));await tick();
 assert.equal(writes.length,0);
 input.value='/agents';input.dispatchEvent(new w.Event('input',{bubbles:true}));await tick();await tick();const option=[...d.querySelectorAll('.command-palette-list button')].find(b=>b.querySelector('strong').textContent==='/agents');assert(option);option.click();await tick();await tick();assert(d.getElementById('shell-agents-dialog').open);assert.equal(input.value,'');assert.equal(writes.length,0,'a UI command never falls through to send or native mutation');
 d.querySelector('[aria-label="Đóng trạng thái hội thoại"]').click();await tick();
 input.value='Keep unsent draft';input.dispatchEvent(new w.Event('input',{bubbles:true}));assert(!d.querySelector('#controlled-detail [aria-label="Lệnh /"]'));assert.equal(d.querySelectorAll('#controlled-detail .cc-picker-button').length,1);await w.chatShell.openThreadTools('agents');await tick();assert(d.getElementById('shell-agents-dialog').open);assert.equal(input.value,'Keep unsent draft','manual UI commands never consume an ordinary draft');d.querySelector('[aria-label="Đóng trạng thái hội thoại"]').click();await tick();const fragment=d.createDocumentFragment(),old=d.createElement('article');old.textContent='Historical context match';fragment.append(old);w.monitorControl.showSearchContext(id,fragment);assert.equal(input.value,'Keep unsent draft');assert(d.querySelector('.control-search-context').contains(old));assert.throws(()=>w.monitorControl.showSearchContext(other,d.createDocumentFragment()),/không khớp/);
 state.version++;state.threads[0].messages[0].text='Newest live text after poll';d.dispatchEvent(new w.Event('visibilitychange'));await tick();assert(d.querySelector('.control-search-context').contains(old),'polling keeps the selected historical context');assert.equal(input.value,'Keep unsent draft');d.querySelector('.control-search-return').click();assert(!d.querySelector('.control-search-context'));assert(d.querySelector('[data-message=live]').textContent.includes('Newest live text after poll'));assert.equal(input.value,'Keep unsent draft');
 w.jumpToChatSearchResult=async value=>jumps.push(value);d.querySelector('.chat-search-toggle').click();const search=d.querySelector('.chat-search-bar input');search.value='fixture';search.dispatchEvent(new w.Event('input',{bubbles:true}));await new Promise(r=>setTimeout(r,350));await tick();d.querySelector('.chat-search-result').click();await tick();assert.equal(jumps.length,1);assert.equal(jumps[0].thread_id,id);assert.equal(jumps[0].sequence,11);assert.equal(jumps[0].history_version,'v1');assert.equal(input.value,'Keep unsent draft');
 assert.equal(writes.length,0);d.querySelector('[aria-label="Đóng tìm trong chat"]').click();input.value='';input.dispatchEvent(new w.Event('input',{bubbles:true}));native.status={type:'idle'};native.resume={available:true,reason:'interrupted',turn_id:'exact-last-interrupted',epoch:'fixture'};
 assert(!d.querySelector('#controlled-detail [aria-label="Làm mới"]'));d.dispatchEvent(new w.Event('visibilitychange'));await tick();await tick();const primary=d.querySelector('#controlled-detail .control-composer [type=submit]');assert.equal(primary.dataset.action,'continue');assert.equal(primary.getAttribute('aria-label'),'Tiếp tục');assert(!primary.disabled);w.monitorControl.quoteSelection('Retained quote context');assert.equal(primary.dataset.action,'send');assert(primary.disabled,'quote-only draft cannot Continue or dispatch an empty Send');primary.click();assert.equal(writes.length,0);d.querySelector('[aria-label="Bỏ đoạn trích dẫn"]').click();assert.equal(primary.dataset.action,'continue');
 input.value='Actual new instruction';input.dispatchEvent(new w.Event('input',{bubbles:true}));assert.equal(primary.dataset.action,'send','a ready draft takes precedence over Continue');input.value='';input.dispatchEvent(new w.Event('input',{bubbles:true}));assert.equal(primary.dataset.action,'continue');
 d.querySelector('#controlled-detail .control-composer').dispatchEvent(new w.Event('submit',{bubbles:true,cancelable:true}));await tick();assert.equal(writes.length,0,'empty keyboard submit never starts Continue');primary.click();primary.click();await tick();await tick();assert.equal(writes.length,1);assert.equal(writes[0].body.action,'resume_interrupted');assert.equal(writes[0].body.expected_turn_id,'exact-last-interrupted');assert(writes[0].body.user_action);assert.equal(input.value,'');
 w.chatShell.openAccounts();assert(d.querySelector('.chat-search-toggle').hidden,'Ctrl+F/search is disabled away from an authenticated visible chat');assert.equal(writes.length,1);
 console.log('PASS chat tools integration: real /agents palette UI routing, exact toolbar search jump, bounded owned history with live poll/draft preservation and explicit exact native Continue only');
}finally{dom.window.close();}})().catch(e=>{console.error(e);process.exitCode=1;});
