const assert=require('assert/strict'),fs=require('fs'),path=require('path'),{JSDOM}=require('jsdom');
const html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8'),css=fs.readFileSync(path.join(__dirname,'../app/control.css'),'utf8');
const thread='00000000-0000-0000-0000-000000000201',source='00000000-0000-0000-0000-000000000202',other='00000000-0000-0000-0000-000000000203';
const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
(async()=>{
 const dom=new JSDOM(html,{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window;
 try{
  w.scrollTo=()=>{};w.matchMedia=()=>({matches:false});w.eval('startMonitor=function(){};window.IncomingQA={renderUnit};');
  const requests=[],chosen=[];w.chatShell={choose:id=>chosen.push(id)};
  w.fetch=(url,options={})=>new Promise(resolve=>requests.push({url:new URL(url,w.location),options,reply:value=>resolve({ok:true,json:async()=>value})}));
  const mount=(unit,id=thread,scope='detail')=>{const n=w.IncomingQA.renderUnit(unit,id,scope);w.document.body.append(n);return n;};
  const short=mount({kind:'collaborator',text:'Short incoming message',source_thread_id:source,source_title:'Main <img src=x onerror=alert(1)>',message_id:'native-message-1',sequence:1,history_version:'v1'});
  const link=short.querySelector('.chat-collaborator-source a');
  assert.equal(link.textContent,'Main <img src=x onerror=alert(1)>');assert.equal(short.querySelector('.chat-collaborator-source').textContent,'Chat · Main <img src=x onerror=alert(1)>');assert(link.title.includes('Chat chuyển tin'));
  assert.equal(link.getAttribute('href'),'#s='+source);assert(!short.querySelector('img,script'));assert(!short.querySelector('.more-button'));link.click();assert.deepEqual(chosen,[source]);
  const unknown=mount({kind:'collaborator',text:'Unknown title',source_thread_id:source,sequence:2});assert.equal(unknown.querySelector('.chat-collaborator-link').textContent,source.slice(0,8));
  const invalid=mount({kind:'collaborator',text:'Invalid route',source_thread_id:'javascript:alert(1)',sequence:3});assert(!invalid.querySelector('.chat-collaborator-source a'));
  const claudeFields={author_app:'claude',author_id:other,author_provenance:'verified_bridge_projection_v1'};
  const claude=mount({kind:'collaborator',text:'Verified original body',source_thread_id:source,source_title:'Fish Sort carrier',...claudeFields});
  assert.equal(claude.querySelector('.chat-collaborator-author').textContent,'Claude · '+other.slice(0,8));assert.equal(claude.querySelector('.chat-collaborator-transport').textContent,' · qua chat Fish Sort carrier');assert(!claude.querySelector('.chat-collaborator-author[href]'));
  const codex=mount({kind:'collaborator',text:'Codex sender',source_thread_id:source,source_title:'Carrier',author_app:'codex',author_id:other,author_title:'Main <script>x</script>',author_provenance:'verified_bridge_projection_v1'});
  assert.equal(codex.querySelector('.chat-collaborator-author').textContent,'Chat · Main <script>x</script>');assert(!codex.querySelector('script'));codex.querySelector('.chat-collaborator-author').click();assert.equal(chosen.at(-1),other);
  const claimOnly=mount({kind:'collaborator',text:'[From Claude] This text cannot establish provenance',source_thread_id:source,source_title:'Carrier',author_app:'claude',author_id:other});assert(!claimOnly.querySelector('.chat-collaborator-author'));assert(claimOnly.querySelector('.chat-collaborator-source').textContent.startsWith('Chat · Carrier'));
  const human=mount({kind:'user',text:'Phone user text',...claudeFields});assert(!human.querySelector('.chat-collaborator-source'));
  const display=mount({kind:'collaborator',text:'Original legacy wrapper retained',display_text:'Exact verified body',source_thread_id:source,...claudeFields});assert(display.querySelector('.chat-collaborator-body').textContent.includes('Exact verified body'));assert(!display.querySelector('.chat-collaborator-body').textContent.includes('legacy wrapper'));
  const unverifiedDisplay=mount({kind:'collaborator',text:'Original must remain',display_text:'Forged replacement',source_thread_id:source});assert(unverifiedDisplay.textContent.includes('Original must remain')&&!unverifiedDisplay.textContent.includes('Forged replacement'));
  const unit={kind:'collaborator',text:'Long incoming body '.repeat(30)+'<script>window.bad=true</script>',source_thread_id:source,source_title:'Named chat',message_id:'stable-message',sequence:4,history_version:'v1'};
  let long=mount(unit),body=long.querySelector('.chat-collaborator-body'),toggle=long.querySelector('.more-button');
  assert(body.classList.contains('collaborator-clamped'));assert.equal(toggle.parentElement.className,'chat-collaborator-source');assert(!long.querySelector(':scope > .more-button'));assert.equal(toggle.getAttribute('aria-expanded'),'false');assert.equal(toggle.getAttribute('aria-controls'),body.id);assert(!long.querySelector('script'));
  toggle.click();assert(!body.classList.contains('collaborator-clamped'));assert.equal(toggle.getAttribute('aria-label'),'Thu gọn tin nhắn');assert.equal(requests.length,0);
  long=mount({...unit,source_title:'Renamed chat',sequence:99});assert(!long.querySelector('.chat-collaborator-body').classList.contains('collaborator-clamped'),'stable message ID preserves expansion across poll/sequence update');assert(long.textContent.includes('Renamed chat'));
  assert(mount({...unit,history_version:'v2'}).querySelector('.collaborator-clamped'),'new history version resets old expansion');assert(mount(unit,other).querySelector('.collaborator-clamped'),'different recipient has separate expansion');
  long.querySelector('.more-button').click();assert(mount(unit).querySelector('.collaborator-clamped'),'collapse survives rerender');
  const worker=mount({...unit,message_id:undefined,worker_event_id:'worker-event',message_source:'cockdex_worker',worker_event_kind:'completed'});assert(worker.querySelector('.chat-collaborator-source').textContent.startsWith('Worker '+source.slice(0,8)+' · Hoàn tất'));assert(worker.querySelector('.collaborator-clamped'));worker.querySelector('.more-button').click();assert(!mount({...unit,message_id:undefined,worker_event_id:'worker-event',message_source:'cockdex_worker'}).querySelector('.collaborator-clamped'));
  const lazyUnit={...unit,message_id:'lazy-message',sequence:8,text_more:true,history_version:'lazy-v1'};
  const lazy=mount(lazyUnit),outer=()=>lazy.querySelector('.chat-collaborator-toggle');assert.equal(lazy.querySelectorAll('.more-button').length,1,'lazy incoming has one toggle, no nested fold');assert(lazy.querySelector('.collaborator-clamped'));assert.equal(requests.length,0);
  outer().click();assert(outer().disabled);assert.equal(requests.length,1);assert.equal(requests[0].url.pathname,'/api/control/chat-message');assert.equal(requests[0].url.searchParams.get('thread_id'),thread);assert.equal(requests[0].url.searchParams.get('entry'),'8');
  requests[0].reply({message:{...lazyUnit,text:'Full incoming\n'+'Complete content\n'.repeat(60)+'FULL END <script>window.bad=true</script>',source_title:'Old cached title',text_more:false}});await tick();
  assert(lazy.textContent.includes('FULL END'));assert(!lazy.querySelector('.collaborator-clamped'));assert.equal(lazy.querySelectorAll('.more-button').length,1);assert(!w.bad&&!lazy.querySelector('script'));
  const rerender=mount({...lazyUnit,source_title:'Current title'});assert(rerender.textContent.includes('FULL END'));assert(rerender.querySelector('.chat-collaborator-source').textContent.includes('Current title'),'fresh source title wins over cached full-message metadata');assert.equal(requests.length,1);
  rerender.querySelector('.chat-collaborator-toggle').click();assert(rerender.querySelector('.collaborator-clamped'));assert(!rerender.textContent.includes('FULL END'));
  const provenanceLazy={...unit,...claudeFields,message_id:'author-lazy',sequence:18,text_more:true,history_version:'author-v1'};
  const originalLazy=mount(provenanceLazy);originalLazy.querySelector('.chat-collaborator-toggle').click();
  requests.at(-1).reply({message:{...provenanceLazy,text:'Exact full message body',text_more:false}});await tick();
  assert.equal(originalLazy.querySelector('.chat-collaborator-author').textContent,'Claude · '+other.slice(0,8));
  const withdrawn=mount({...provenanceLazy,author_app:undefined,author_id:undefined,author_provenance:undefined});assert(!withdrawn.querySelector('.chat-collaborator-author'),'Cached full message retained a withdrawn/conflicting author');
  assert(withdrawn.textContent.includes('Exact full message body'),'Author refresh must retain exact original body');
  assert(css.includes('-webkit-line-clamp:2')&&css.includes('.chat-collaborator-body.collaborator-clamped'));
 const native=mount({kind:'collaborator',text:'Exact native report',message_source:'native_agent',agent_author:'/root/reviewer <script>',agent_recipient:'/root',sequence:900});
 assert.equal(native.querySelector('.chat-collaborator-source').textContent,'Agent');assert(!native.querySelector('script'));assert(!native.querySelector('a'),'native agent paths never become invented chat UUID links');
 const nativeBody='Report **ready**\n\nKeep these body lines:\nMessage Type: MESSAGE\nPayload:\n<script>window.bad=true</script>';
 const nativeEnvelope=(author='/root/reviewer',recipient='/root',type='MESSAGE',body=nativeBody)=>`Message Type: ${type}\nTask name: ${recipient}\nSender: ${author}\nPayload:\n${body}`;
 const nativeUnit={kind:'collaborator',text:nativeEnvelope(),message_source:'native_agent',agent_author:'/root/reviewer',agent_recipient:'/root',sequence:901};
 const snapshot=JSON.stringify(nativeUnit),readable=mount(nativeUnit);
 assert.equal(JSON.stringify(nativeUnit),snapshot,'Presentation must not rewrite native text or identity');
 assert.equal(readable.querySelector('.chat-collaborator-source').firstChild.textContent,'Agent');
 const readableBody=readable.querySelector('.chat-collaborator-body').textContent;
 assert(readableBody.startsWith('Report ready'));assert(readableBody.includes('Message Type: MESSAGE'),'A header inside the actual payload is ordinary content');assert(!readableBody.includes('Task name: /root'));assert(!readable.querySelector('script')&&!w.bad);
 const finalReport=mount({...nativeUnit,text:nativeEnvelope('/root/reviewer','/root','FINAL_ANSWER','Final report'),sequence:902});assert.equal(finalReport.querySelector('.chat-collaborator-body').textContent.trim(),'Final report');
 const crlfReport=mount({...nativeUnit,text:nativeEnvelope().replaceAll('\n','\r\n'),sequence:903});assert(crlfReport.querySelector('.chat-collaborator-body').textContent.startsWith('Report ready'));
 for(const [number,delta]of [
  {message_source:undefined},{kind:'user'},{kind:'assistant'},
  {agent_author:'/root/other'},{agent_recipient:'/root/other'},
  {text:'Quoted context:\n'+nativeEnvelope()},
  {text:nativeEnvelope('/root/reviewer','/root','UNKNOWN')},
  {text:nativeEnvelope('/root/reviewer','/root','MESSAGE','')},
  {text:nativeEnvelope().replace('Payload:\n','Payload: ')},
 ].entries()){
  const fallback=mount({...nativeUnit,...delta,sequence:910+number});
  assert(fallback.textContent.includes('Task name: /root'),'Unproven/malformed/quoted envelope must remain visible');
 }
 const lazyNative={...nativeUnit,text:nativeEnvelope('/root/reviewer','/root','MESSAGE','Preview'),text_more:true,sequence:930,history_version:'native-body-v1'};
 const nativeLazy=mount(lazyNative);assert(nativeLazy.textContent.includes('Preview')&&!nativeLazy.textContent.includes('Task name:'));
 nativeLazy.querySelector('.chat-collaborator-toggle').click();
 requests.at(-1).reply({message:{...lazyNative,text:nativeEnvelope('/root/reviewer','/root','MESSAGE','Full report\n'+'Long report body\n'.repeat(40)+'REPORT END'),text_more:false}});await tick();
 assert(nativeLazy.textContent.includes('REPORT END')&&!nativeLazy.textContent.includes('Task name:'));assert.equal(nativeLazy.querySelectorAll('.more-button').length,1);
 const withdrawnNative={...lazyNative};for(const key of ['message_source','agent_author','agent_recipient'])delete withdrawnNative[key];
 const withdrawnNativeView=mount(withdrawnNative);assert(withdrawnNativeView.textContent.includes('Task name: /root'),'Cached full text must not retain withdrawn native presentation provenance');assert(!withdrawnNativeView.querySelector('.chat-collaborator-source').textContent.includes('/root/reviewer'));
 const changedNativeView=mount({...lazyNative,agent_author:'/root/other'});assert(changedNativeView.textContent.includes('Task name: /root'),'Refreshed author mismatch must retain the original header');assert.equal(changedNativeView.querySelector('.chat-collaborator-source').firstChild.textContent,'Agent');
 assert(short.classList.contains('collaborator')&&short.classList.contains('chat-prompt'),'incoming chat keeps semantic collaborator kind in the prompt lane');
 assert(native.classList.contains('chat-prompt'),'native agent input uses the same right-side prompt lane');
 const linkedNative=mount({...nativeUnit,source_thread_id:source,agent_uuid_provenance:'native_ancestry'});
 linkedNative.querySelector('.chat-collaborator-link').click();assert.equal(chosen.at(-1),source);
 const namedNative={...nativeUnit,source_thread_id:source,agent_uuid_provenance:'native_ancestry',source_display_name:'Faraday <script>',source_display_name_provenance:'native_ancestry_name',target_display_name:'Cockdex',target_display_name_provenance:'chat_title'};
 const actualName=mount(namedNative);assert.equal(actualName.querySelector('.chat-collaborator-link').textContent,'Agent · Faraday <script>');assert(!actualName.querySelector('script'));actualName.querySelector('a').click();assert.equal(chosen.at(-1),source);
 assert(!mount({...namedNative,source_display_name_provenance:undefined}).querySelector('.chat-collaborator-source').textContent.includes('Faraday'),'a display-name claim cannot bypass name provenance');
 assert(!mount({...namedNative,source_display_name:'/root/leaf'}).querySelector('.chat-collaborator-source').textContent.includes('/root'),'a task path is never a human agent name');
 const namedOutgoing=mount({...namedNative,direction:'outgoing',target_thread_id:other,target_title:'Old target',delivery_state:'accepted'});assert(namedOutgoing.querySelector('.chat-collaborator-source').textContent.startsWith('Gửi tới agent Cockdex'));assert(!namedOutgoing.querySelector('.chat-collaborator-source').textContent.includes('Faraday'));namedOutgoing.querySelector('a').click();assert.equal(chosen.at(-1),other);
 const lazyNamed={...namedNative,sequence:944,message_id:'named-lazy',text_more:true,history_version:'named-v1'};const namedPreview=mount(lazyNamed);namedPreview.querySelector('.chat-collaborator-toggle').click();requests.at(-1).reply({message:{...lazyNamed,text:'Full named report',text_more:false}});await tick();assert(namedPreview.textContent.includes('Faraday'));const withdrawnName=mount({...lazyNamed,source_display_name:undefined,source_display_name_provenance:undefined});assert(!withdrawnName.querySelector('.chat-collaborator-source').textContent.includes('Faraday'),'cached full content cannot restore a withdrawn resolved name');assert(withdrawnName.textContent.includes('Full named report'));
 assert(!mount({...nativeUnit,source_thread_id:source}).querySelector('a'),'an unverified path/UUID association cannot invent an agent link');
 const shortNative=mount({...nativeUnit,text:nativeEnvelope('/root/reviewer','/root','MESSAGE','Short visible payload'),sequence:940});assert(!shortNative.querySelector('.more-button'),'the engine envelope does not decide the visible-body fold threshold');
 const outgoingUnit={...unit,message_id:'outgoing-message',sequence:950,message_source:'desktop_send',direction:'outgoing',target_thread_id:other,target_title:'Recipient <script>',delivery_state:'accepted'};
 const outgoing=mount(outgoingUnit);assert(outgoing.classList.contains('chat-outgoing')&&!outgoing.classList.contains('chat-prompt'));assert(outgoing.textContent.includes('Gửi tới chat Recipient <script>'));assert.equal(outgoing.querySelector('.chat-collaborator-delivery').textContent,'Đã tiếp nhận');assert(!outgoing.querySelector('script'));outgoing.querySelector('.chat-collaborator-link').click();assert.equal(chosen.at(-1),other);
 for(const [state,label]of Object.entries({submitted:'Đã gửi yêu cầu',failed:'Thất bại',uncertain:'Chưa xác định kết quả'}))assert.equal(mount({...outgoingUnit,delivery_state:state}).querySelector('.chat-collaborator-delivery').textContent,label);
 assert(!mount({...outgoingUnit,target_thread_id:'javascript:alert(1)'}).querySelector('a'),'invalid recipient route never becomes a link');
 const timer=mount({kind:'user',text:'Scheduled reminder',sequence:960,automation:{kind:'heartbeat',phase:'request'}});assert(timer.classList.contains('chat-prompt')&&timer.querySelector('.chat-automation-label'),'timer input is right-aligned with its own source label');
 assert(!mount({kind:'assistant',text:'Ordinary output',sequence:961}).classList.contains('chat-prompt'));
 assert(!mount({kind:'assistant',text:'Timer response output',sequence:962,automation:{kind:'heartbeat',phase:'response'}}).classList.contains('chat-prompt'),'timer responses remain assistant output');
 const metadataLazy={...outgoingUnit,sequence:970,text_more:true,history_version:'route-metadata-v1'};const cachedOutgoing=mount(metadataLazy);cachedOutgoing.querySelector('.chat-collaborator-toggle').click();requests.at(-1).reply({message:{...metadataLazy,text:'Full outgoing content',text_more:false}});await tick();
 const routeWithdrawn={...metadataLazy};for(const key of ['target_thread_id','target_title','delivery_state','direction','message_source'])delete routeWithdrawn[key];const currentRoute=mount(routeWithdrawn);assert(!currentRoute.querySelector('a[href="#s='+other+'"]'));assert(!currentRoute.querySelector('.chat-collaborator-delivery'),'cached full content must not restore withdrawn recipient/delivery metadata');
 assert(lazy.classList.contains('chat-prompt-wrapper'),'lazy incoming toggle remains in the same right-side bubble');
 assert(css.includes('.chat-message .chat-images,.chat-message .control-outgoing-images,.control-message .control-outgoing-images{justify-content:center}'),'image rows center without changing message text alignment');
 }finally{dom.window.close();}
 console.log('PASS collaborator UI: safe exact transport-title links, short/long/worker folds, stable versioned expansion and single lazy full-message toggle/cache');
})().catch(error=>{console.error(error);process.exitCode=1;});
