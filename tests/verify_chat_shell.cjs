const fs=require('fs'),assert=require('assert/strict');
const {JSDOM}=require('jsdom');
const root=require('path').join(__dirname,'../app/');
const html=fs.readFileSync(root+'index.html','utf8');
const shell=fs.readFileSync(root+'chat-shell.js','utf8');
const css=fs.readFileSync(root+'chat-shell.css','utf8');
{
 const parsed=new JSDOM(html),document=parsed.window.document;
 assert.equal(document.compatMode,'CSS1Compat','standards doctype must survive shell generation');
 const styles=[...document.head.querySelectorAll('style,link[rel=stylesheet]')];
 assert.equal(styles.at(-1).getAttribute('href'),'/view-options.css','shared toolbar overrides belong last in head');
 assert.equal(styles.at(-2).getAttribute('href'),'/chat-shell.css','shell follows account presentation');
 assert.equal(styles.at(-3).getAttribute('href'),'/accounts.css','account stylesheet follows controller');
 assert.equal(document.body.querySelector('meta,title,style,link[rel=stylesheet]'),null,'BOM/body parsing must not move stylesheet nodes out of head');
 assert(!/animation[^;{}]*infinite|backdrop-filter\s*:|\bfilter\s*:\s*blur/i.test(css),'shell has no perpetual repaint or backdrop blur');
 parsed.window.close();
}
const ids={a:'00000000-0000-0000-0000-000000000001',b:'00000000-0000-0000-0000-000000000002',c:'00000000-0000-0000-0000-000000000003',desktop:'00000000-0000-0000-0000-000000000004'};
const now=Date.now()/1000;
const base={now,loading_sessions:0,pool_health:{weekly_remaining:890,hourly_remaining:1135,auth_errors:2},sessions:[
 {id:ids.a,title:'# Build release ## Context hidden details',cwd:'D:/Project',model:'gpt-test',status:'running',last_activity:now-10,conversation_preview:[{kind:'user',text:'Please build this release.',sequence:1,timestamp:now-20},{kind:'assistant',text:'Checking release files.',sequence:2,timestamp:now-10}],timeline:[{kind:'group',count:1,command_count:1,pending_count:1,label:'Đang chạy build.ps1',since:now-5,sequence:3}]},
 {id:ids.b,title:'Review changes',cwd:'D:/Other',model:'gpt-test',status:'done',last_activity:now-100},
 {id:ids.desktop,title:'Private desktop',status:'running',last_activity:now,desktop:true},
]};
function setup(mobile=false,url='http://127.0.0.1:8765/',userAgent='',storage={},orientationType='',loadSearch=false){
 const dom=new JSDOM(html,{url,runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window;
 w.scrollTo=()=>{};
 for(const [key,value]of Object.entries(storage))w.localStorage.setItem(key,value);
 if(userAgent)Object.defineProperty(w.navigator,'userAgent',{value:userAgent,configurable:true});
 let isMobile=mobile;
 const mql=new w.EventTarget();Object.defineProperty(mql,'matches',{get:()=>isMobile});mql.media='(max-width:760px)';
 w.matchMedia=query=>query==='(max-width:760px)'?mql:{matches:false,addEventListener(){}};
 Object.defineProperty(w,'innerHeight',{value:840,writable:true,configurable:true});
 const viewport=new w.EventTarget();viewport.height=840;Object.defineProperty(w,'visualViewport',{value:viewport,configurable:true});
 let orientation=null;
 if(orientationType){orientation=new w.EventTarget();orientation.type=orientationType;Object.defineProperty(w.screen,'orientation',{value:orientation,configurable:true});}
 const embeds=[],newCalls=[],pairCalls=[];
 let currentControl={threads:[],pending:[]};
 const main=w.document.createElement('div');main.className='control-main';const draft=w.document.createElement('textarea');draft.className='test-draft';main.append(draft);
 w.monitorControl={owns:id=>currentControl.threads.some(t=>t.id===id),getState:()=>currentControl,
  embed(host,id){embeds.push({host:host.id,id});if(main.parentNode!==host)host.replaceChildren(main);},
  newChat(){newCalls.push(true);},pairPhone(){pairCalls.push(true);}};
 w.eval(`startMonitor=function(){applyView();readHash();};refresh=async()=>{};window.T={settings,views,renderUnit,renderDetail,getSelected:()=>selected,setPage};`);
 w.eval(fs.readFileSync(root+'view-options.js','utf8'));
 if(loadSearch)w.eval(fs.readFileSync(root+'chat-search.js','utf8'));
 w.eval(shell);
 const deliver=control=>{currentControl=structuredClone(control);w.dispatchEvent(new w.CustomEvent('monitor-control-state',{detail:currentControl}));};
 return {dom,w,embeds,newCalls,pairCalls,draft,deliver,mobile(value){isMobile=value;mql.dispatchEvent(new w.Event('change'));},viewport,orientation};
}
function mutations(w,fn){const obs=new w.MutationObserver(()=>{});obs.observe(w.document.documentElement,{attributes:true,characterData:true,childList:true,subtree:true});fn();const records=obs.takeRecords();obs.disconnect();return records;}
async function navigationIdle(w){for(let i=0;i<30;i++){await new Promise(resolve=>setTimeout(resolve,5));if(!w.CockdexNavigation?.pending)return;}throw new Error('Navigation remained pending');}
async function baseRegressions(){
{
 const {dom,w,embeds,newCalls,pairCalls,draft,deliver}=setup();
 try{
  const d=w.document,app=d.querySelector('.app-shell');
  assert.equal(d.querySelector('.sidebar-brand strong').textContent,'Cockdex');
  assert.equal(d.querySelector('.shell-welcome h2').textContent,'Cockdex');
  assert.equal(d.getElementById('shell-chat-title').textContent,'Tất cả phiên');
  assert.equal(d.getElementById('overview-workspace').hidden,false,'normal startup opens all sessions');
  assert.equal(d.querySelectorAll('.shell-mark img').length,2,'brand uses the combined Cockpit knot icon');
  assert.equal(d.querySelector('.shell-mark img').getAttribute('src'),'/monitor.png');
  w.T.setPage('tasks');
  assert.equal(d.querySelector('.sidebar-filter').hidden,true,'search input is not duplicated in the sidebar at rest');
  d.getElementById('shell-search').click();assert.equal(d.querySelector('.sidebar-filter').hidden,false);
  assert.equal(d.activeElement,d.getElementById('search'));
  d.getElementById('search').dispatchEvent(new w.KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
  assert.equal(d.querySelector('.sidebar-filter').hidden,true);assert.equal(d.activeElement,d.getElementById('shell-search'));
  d.dispatchEvent(new w.KeyboardEvent('keydown',{key:'k',ctrlKey:true,bubbles:true}));assert.equal(d.querySelector('.sidebar-filter').hidden,false);
  d.getElementById('search').dispatchEvent(new w.KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
  w.T.setPage('overview');
  w.chatShell.update(structuredClone(base));
  const overviewCard=d.querySelector(`#overview-collection [data-session="${ids.a}"]`);
  assert(overviewCard.querySelector('.feed').textContent.includes('Please build this release.'),'running overview card shows recent user text even when newest timeline unit is a tool');
  assert(overviewCard.querySelector('.feed').textContent.includes('Checking release files.'),'overview card shows recent assistant text');
  const previewFeed=overviewCard.querySelector('.feed');
  assert.equal(previewFeed.querySelector('.activity-label').textContent,'Đang chạy build.ps1');
  assert.equal(previewFeed.querySelectorAll('.spinner').length,1,'pending group is not repeated as a live row');
  const afterCommand=structuredClone(base);
  Object.assign(afterCommand.sessions[0].timeline[0],{pending_count:0,label:'Đã chạy build.ps1',duration:5});
  afterCommand.sessions[0].drafting_since=now;
  w.chatShell.update(afterCommand);
  assert.equal(overviewCard.querySelector('.feed'),previewFeed,'the running card retains its scrolling element');
  assert(previewFeed.textContent.includes('Đã chạy build.ps1'));
  assert(previewFeed.textContent.includes('Đang suy nghĩ'));
  afterCommand.sessions[0].status='done';
  w.chatShell.update(afterCommand);
  assert.equal(previewFeed.querySelector('.live-chat-row'),null);
  w.chatShell.update(structuredClone(base));
  assert.equal(d.querySelectorAll('.chat-list-row').length,3,'fresh all-sessions view includes CLI and Desktop chats');
  assert.equal(d.querySelector(`[data-session="${ids.a}"] .chat-list-title`).textContent,'Build release','title strips appended context');
  assert.equal(d.getElementById('mobile-hourly').textContent,'1.135%','pool sum preserved above 100%');
  assert.equal(d.getElementById('mobile-auth').textContent,'2');
  d.querySelector('.overview-toolbar .view-options-filter').click();const search=d.getElementById('search');search.focus();
  assert.equal(mutations(w,()=>{for(let i=0;i<5;i++)w.chatShell.update(structuredClone(base));}).length,0,'overview poll preserves the opened shared sheet and its focused fields');
  assert.equal(d.activeElement,search);search.dispatchEvent(new w.KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));
  assert.equal(d.querySelector('.view-options-panel').open,false,'Escape closes the sheet while search is focused');
  await navigationIdle(w);
  const a=d.querySelector(`[data-session="${ids.a}"]`);a.focus();
  let scrollMeasures=0;const feed=overviewCard.querySelector('.feed');
  Object.defineProperty(feed,'scrollHeight',{get(){scrollMeasures++;return 0;},configurable:true});
  const idleMutations=mutations(w,()=>{for(let i=0;i<20;i++)w.chatShell.update({...structuredClone(base),now:now+i});});
  assert.equal(idleMutations.length,0,'unchanged polls produce zero mutations across the shell');
  assert.equal(scrollMeasures,0,'unchanged medium snippets do not force scroll geometry measurements');
  assert.equal(d.activeElement,a);assert.equal(d.querySelector(`[data-session="${ids.a}"]`),a);
  a.click();assert.equal(w.T.getSelected(),ids.a);assert.equal(d.getElementById('detail').hidden,false);
  assert.equal(embeds.at(-1).host,'readonly-detail');assert.equal(d.getElementById('shell-chat-title').textContent,'Build release');
  assert(!app.classList.contains('sidebar-collapsed'),'choosing a desktop chat keeps sidebar open');
  const embedCount=embeds.length;a.click();assert.equal(embeds.length,embedCount,'same chat does not remount controller');
  // A pending controller chat joins the rail, keeps its original route and mounts inline.
  const waiting={key:'request-1',thread_id:ids.c,state:'pending',method:'item/tool/requestUserInput'};
  deliver({threads:[{id:ids.c,title:'Interactive chat',cwd:'D:/Interactive',status:'running',messages:[]}],pending:[waiting]});
  const c=d.querySelector(`[data-session="${ids.c}"]`);assert(c);assert.equal(d.querySelector('.chat-list-heading').textContent,'Cần bạn xử lý');
  assert.equal(c.querySelector('.chat-list-meta').textContent,'Cần trả lời');
  c.click();assert.equal(embeds.at(-1).host,'controlled-detail');assert.equal(d.getElementById('detail').hidden,true);
  assert.equal(d.getElementById('controlled-detail').hidden,false);draft.value='Keep this draft';draft.focus();
  assert.equal(mutations(w,()=>deliver({threads:[{id:ids.c,title:'Interactive chat',cwd:'D:/Interactive',status:'running',messages:[]}],pending:[waiting]})).length,0,'same control snapshot does not mutate forms or rail');
  assert.equal(d.activeElement,draft);assert.equal(draft.value,'Keep this draft');
  w.T.settings.search='Review';w.chatShell.update(structuredClone(base));assert.equal(d.querySelectorAll('.chat-list-row').length,1);
  assert.equal(d.getElementById('shell-chat-title').textContent,'Interactive chat','filtering sidebar never changes selected header');
  w.T.settings.search='no such conversation';w.chatShell.update(structuredClone(base));
  const empty=d.querySelector('#collection > .empty');assert(empty);
  assert.equal(mutations(w,()=>w.chatShell.update(structuredClone(base))).length,0,'empty list is stable');assert.equal(d.querySelector('#collection > .empty'),empty);
  w.T.settings.search='';w.chatShell.update(structuredClone(base));
  const deepId='00000000-0000-0000-0000-000000000099';
  w.chatShell.choose(deepId);w.chatShell.detailRendered({id:deepId,title:'Deep link outside source filter',cwd:'D:/QA',status:'running',model:'test'});
  w.chatShell.update(structuredClone(base));
  assert.equal(d.getElementById('shell-chat-title').textContent,'Deep link outside source filter');
  assert.equal(d.querySelector(`[data-session="${deepId}"]`),null,'detail metadata does not insert an excluded chat into the rail');
  w.T.setPage('accounts');assert.equal(d.getElementById('shell-chat-title').textContent,'Tài khoản');assert(!app.classList.contains('sidebar-collapsed'));
  w.T.setPage('stats');assert.equal(d.getElementById('shell-chat-title').textContent,'Thống kê');assert.equal(d.querySelector('.shell-footer').hidden,true);
  d.getElementById('shell-new').click();d.getElementById('shell-phone').click();assert.equal(newCalls.length,1);assert.equal(pairCalls.length,1);
  d.getElementById('sidebar-close').click();assert(app.classList.contains('sidebar-collapsed'));assert.equal(d.getElementById('app-sidebar').inert,true);
  d.getElementById('sidebar-open').click();assert(!app.classList.contains('sidebar-collapsed'));assert.equal(d.getElementById('app-sidebar').inert,false);
 }finally{dom.window.close();}
}
{
 const {dom,w,mobile,viewport,draft}=setup(true);
 try{
  const d=w.document,app=d.querySelector('.app-shell'),rail=d.getElementById('app-sidebar'),content=d.querySelector('.app-content');
  w.chatShell.update(structuredClone(base));
  assert.equal(rail.inert,true,'closed mobile rail is not keyboard-accessible');
  const open=d.getElementById('sidebar-open');open.focus();open.click();
  assert(app.classList.contains('sidebar-open'));assert.equal(content.inert,true);assert.equal(rail.inert,false);assert.equal(d.activeElement,d.getElementById('sidebar-close'));
  d.dispatchEvent(new w.KeyboardEvent('keydown',{key:'Escape',bubbles:true}));assert(!app.classList.contains('sidebar-open'));assert.equal(d.activeElement,open);assert.equal(content.inert,false);
  await navigationIdle(w);
  open.click();d.querySelector(`[data-session="${ids.a}"]`).click();assert(!app.classList.contains('sidebar-open'));
  mobile(false);assert.equal(rail.inert,false,'desktop breakpoint restores rail');mobile(true);assert.equal(rail.inert,true);
  // VisualViewport shrink follows keyboard without scrolling or replacing the draft.
  d.body.append(draft);draft.focus();viewport.height=450;viewport.dispatchEvent(new w.Event('resize'));
  assert.equal(d.documentElement.style.getPropertyValue('--app-height'),'450px');assert(d.documentElement.classList.contains('keyboard-open'));
  viewport.height=840;viewport.dispatchEvent(new w.Event('resize'));assert(!d.documentElement.classList.contains('keyboard-open'));
  assert.equal(d.activeElement,draft);
 }finally{dom.window.close();}
}
{
 const {dom,w,draft}=setup();
 try{
  const d=w.document;w.T.setPage('tasks');w.chatShell.update(structuredClone(base));
  const filter=d.getElementById('shell-filter'),panel=d.getElementById('display-panel');
  filter.click();assert.equal(panel.hidden,false,'the opening click must not immediately dismiss its own popover');
  assert.equal(filter.getAttribute('aria-expanded'),'true');assert.equal(d.querySelector('.sidebar-filter').hidden,true,'filters do not force open a duplicate search field');
  d.getElementById('sort').click();assert.equal(panel.hidden,false,'interacting inside popover leaves it open');
  d.getElementById('sort').dispatchEvent(new w.KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
  assert.equal(panel.hidden,true);assert.equal(d.activeElement,filter,'Escape returns to the visible trigger');
  filter.click();d.getElementById('shell-chat-title').click();assert.equal(panel.hidden,true,'outside clicks dismiss filters');
  d.getElementById('page-overview').click();
  assert.equal(d.getElementById('overview-workspace').hidden,false);assert.equal(d.getElementById('workspace').hidden,true);
  assert.equal(d.querySelectorAll('#overview-collection .card').length,3);assert.equal(d.getElementById('shell-chat-title').textContent,'Tất cả phiên');
  const cards=[...d.querySelectorAll('#overview-collection .card')];w.chatShell.update(structuredClone(base));
  assert.deepEqual([...d.querySelectorAll('#overview-collection .card')],cards,'unchanged background data preserves overview cards');
  cards.find(card=>card.dataset.session===ids.a).click();assert.equal(d.getElementById('overview-workspace').hidden,true);assert.equal(w.T.settings.view,'split');
  assert.equal(d.getElementById('overlay').hidden,true,'overview cards open the normal chat instead of a second overlay');
  assert.equal(w.T.getSelected(),ids.a);
  const many=structuredClone(base);many.sessions=Array.from({length:130},(_,n)=>({...base.sessions[0],id:'00000000-0000-0000-0001-'+String(n).padStart(12,'0'),title:'Fixture '+n}));
  w.chatShell.update(many);d.getElementById('page-overview').click();
  assert.equal(d.querySelectorAll('#overview-collection .card').length,60);
  d.querySelector('.overview-more').click();assert.equal(d.querySelectorAll('#overview-collection .card').length,120);
  d.querySelector('.overview-more').click();assert.equal(d.querySelectorAll('#overview-collection .card').length,130);assert(d.querySelector('.overview-more').hidden);
 }finally{dom.window.close();}
}
{
 const {dom,w}=setup(false,'http://127.0.0.1:8765/','',{'monitor-selected-chat':ids.a});
 try{
  assert.equal(w.document.getElementById('overview-workspace').hidden,false,'stored chat selection never overrides normal overview startup');
  assert(!w.T.getSelected());
  const calls=[];w.fetch=async url=>{calls.push(url);return{ok:true,json:async()=>({})};};
  const fixture=structuredClone(base);fixture.sessions[0].status='idle';
  fixture.sessions.push({id:ids.c,title:'Reply with the single word OK.',status:'done',last_activity:now,system_probe:true},
   {id:'00000000-0000-0000-0000-000000000005',title:'Reply with the single word OK.',status:'done',last_activity:now},
   {id:'unknown',title:'Log API không có mã hội thoại',status:'unknown',last_activity:now,request_only:true},
   {id:'00000000-0000-0000-0000-000000000006',title:'Log API · 00000000',status:'unknown',last_activity:now,request_only:true});
  w.chatShell.update(fixture);
  assert(w.document.querySelector(`#overview-collection [data-session="${ids.a}"] .feed`).textContent.includes('Checking release files.'),'idle cards retain conversation snippets');
  assert.equal(w.document.querySelector(`[data-session="${ids.c}"]`),null,'verified probes excluded from normal conversation list');
  w.dispatchEvent(new w.CustomEvent('monitor-control-state',{detail:{threads:[{id:ids.c,title:'Reply with the single word OK.',status:'disconnected',messages:[]}],pending:[]}}));
  assert.equal(w.document.querySelector(`[data-session="${ids.c}"]`),null,'controller metadata cannot reintroduce a verified probe');
  assert(w.document.querySelector('[data-session="00000000-0000-0000-0000-000000000005"]'),'same prompt without verified probe provenance remains visible');
  assert.equal(w.document.querySelector('[data-session="unknown"]'),null,'unkeyed usage aggregate is not a chat');
  assert.equal(w.document.querySelector('.sidebar-caption>span').textContent,'Các cuộc trò chuyện · Gần đây');assert(!w.document.querySelector('.chat-list-heading'));
  fixture.sessions.push({id:'00000000-0000-0000-0000-000000000007',title:'Previous day',status:'done',last_activity:now-90000});
  w.chatShell.update(fixture);
  assert.equal(w.document.querySelector('.sidebar-caption>span').textContent,'Các cuộc trò chuyện · Gần đây');
  assert.deepEqual([...w.document.querySelectorAll('.chat-list-heading')].map(row=>row.textContent),['Trước đó']);
  assert.equal(w.document.querySelector('[data-session="00000000-0000-0000-0000-000000000006"]'),null,'keyed usage aggregate is not a chat either');
  assert.equal(calls.filter(url=>String(url).includes('/api/history')||String(url).includes('/api/session')).length,0,'overview snippets do not eagerly request individual history pages');
 }finally{dom.window.close();}
}
for(const hash of ['s','control']){
 const {dom,w}=setup(false,'http://127.0.0.1:8765/#'+hash+'='+ids.b);
 try{
  assert.equal(w.T.getSelected(),ids.b,'explicit notification/chat route preserves exact selected conversation');
  assert.equal(w.document.getElementById('overview-workspace').hidden,true);
 }finally{dom.window.close();}
}
{
 const {dom,w,mobile}=setup();
 try{
  const d=w.document,density=d.getElementById('density'),view=d.getElementById('view');
  w.chatShell.update(structuredClone(base));
  density.value='full';density.dispatchEvent(new w.Event('change',{bubbles:true}));
  w.T.setPage('tasks');mobile(true);
  assert.equal(density.closest('#display-panel'),d.getElementById('display-panel'),'inactive overview cannot steal sidebar controls on breakpoint change');
  w.T.setPage('overview');assert.equal(density.closest('.view-options-panel')!==null,true);
  assert.equal(density.value,'full');assert.equal(d.getElementById('density'),density);assert.equal(d.getElementById('view'),view);
  w.T.setPage('tasks');mobile(false);w.T.setPage('overview');
  assert.equal(density.closest('.overview-toolbar')!==null,true);assert.equal(density.value,'full');
 }finally{dom.window.close();}
}
}
assert(css.includes('@media(max-width:760px)')&&css.includes('.sidebar-open .app-sidebar'));
assert(css.includes('.control-composer')&&css.includes('env(safe-area-inset-bottom)'));
assert(css.includes('@media(prefers-reduced-motion:reduce)'));
async function settingsUpdates(){
 for(const android of [false,true]){
  const {dom,w}=setup(false,'http://127.0.0.1:8765/',android?'Android CodexCockpitAndroid/0.1.0':'Windows');
  try{
   const calls=[];let watchdogCalls=0;w.monitorControl.watchdogSettings=async()=>{watchdogCalls++;return{enabled:true}};let payload={current:'0.1.0',latest:'0.2.0',available:true,checking:false,windows_url:'https://github.com/riseongamestudio/Cockdex/releases/download/v0.2.0/windows.zip',android_url:'https://github.com/riseongamestudio/Cockdex/releases/download/v0.2.0/android.apk'};
   w.fetch=async url=>{calls.push(url);return{ok:true,json:async()=>payload};};
   const button=w.document.getElementById('shell-settings');button.focus();button.click();
   await new Promise(resolve=>setTimeout(resolve,0));
   const modal=w.document.getElementById('shell-settings-dialog'),download=modal.querySelector('a');
   assert(modal.open);assert(button.classList.contains('has-update'));assert.equal(download.hidden,false);
   assert.equal(modal.querySelector('#settings-watchdog').closest('.settings-pet').hidden,android,'Desktop recovery setting is hidden on Android');
   assert.equal(watchdogCalls,android?0:1,'Android settings do not query the Desktop-only watchdog');
   assert.equal(download.getAttribute('rel'),'noopener noreferrer');assert(download.href.endsWith(android?'android.apk':'windows.zip'));
   assert(modal.querySelector('.settings-version').textContent.includes('0.1.0'));
   modal.querySelector('.settings-check').click();await new Promise(resolve=>setTimeout(resolve,0));assert(calls.some(url=>url.endsWith('/updates?force=1')));
   payload={...payload,windows_url:'javascript:alert(1)',android_url:'https://evil.test/releases/download/malware.apk'};
   modal.querySelector('.settings-check').click();await new Promise(resolve=>setTimeout(resolve,0));assert.equal(download.hidden,true);assert.equal(download.hasAttribute('href'),false);
   for(const suffix of [':444','?token=unexpected','#unexpected']){
    const link=suffix.startsWith(':')?'https://github.com'+suffix+'/riseongamestudio/Cockdex/releases/download/v0.2.0/app.apk':'https://github.com/riseongamestudio/Cockdex/releases/download/v0.2.0/app.apk'+suffix;
    payload={...payload,windows_url:link,android_url:link};modal.querySelector('.settings-check').click();await new Promise(resolve=>setTimeout(resolve,0));assert(download.hidden&&!download.hasAttribute('href'),'download cannot escape canonical GitHub origin/path through port/query/fragment');
   }
   modal.querySelector('[aria-label="Đóng cài đặt"]').click();assert.equal(modal.open,false);assert.equal(w.document.activeElement,button);
  }finally{dom.window.close();}
 }
}
async function nativeAndroidUpdates(){
 const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
 for(const ua of ['Android CockdexAndroid/0.1.16','Android CockdexAndroid/0.1.20','Android Chrome/130','Windows']){
  const {dom,w}=setup(true,'https://cockdex.test.ts.net/',ua);
  try{
   const calls=[];let deadTailnet=false,origins=['https://user:secret@unsafe.test','https://unsafe.test/path','javascript:alert(1)','http://192.168.1.112:8765','https://cockdex.test.ts.net','https://other-pc-alias.ts.net'];
   let local={available:true,version:'0.1.20',version_code:21,sha256:'a'.repeat(64),size:1048576,download_path:'/download/Cockdex-android.apk'};
   let release={current:'0.1.20',latest:'0.1.16',available:false,checking:false,android_url:'https://github.com/riseongamestudio/Cockdex/releases/download/v0.1.16/Cockdex-android.apk'};
   w.fetch=async(url,options={})=>{calls.push(url);if(options.mode==='no-cors'){assert.equal(options.credentials,'omit');assert(!url.includes('unsafe.test'));assert(url.endsWith('/api/android-update'));if(deadTailnet&&url.includes('other-pc-alias.ts.net'))throw new TypeError('DNS unreachable');return{type:'opaque',status:0};}return{ok:true,json:async()=>url==='/api/android-update'?local:url==='/api/control/connection-info'?{server_id:ids.a,origins}:release};};
   const d=w.document,settings=d.getElementById('shell-settings');settings.click();await tick();
   const download=d.querySelector('.settings-download'),status=d.querySelector('.settings-status'),version=d.querySelector('.settings-version');
   if(ua.includes('/0.1.16')){
    assert(version.textContent.includes('0.1.16'),'native version comes from actual phone UA, never PC version');
    assert(status.textContent.includes('0.1.20'));assert(settings.classList.contains('has-update'));
    assert.equal(download.href,'https://other-pc-alias.ts.net/download/Cockdex-android.apk','old native gets a different server-provided origin and prefers tailnet');
    assert(download.textContent.includes('từ PC'));assert(d.querySelector('.settings-note').textContent.includes('other-pc-alias.ts.net'));
    deadTailnet=true;d.querySelector('.settings-check').click();await tick();assert.equal(download.href,'http://192.168.1.112:8765/download/Cockdex-android.apk','unreachable tailnet DNS cannot beat a reachable supplied LAN alias');deadTailnet=false;
    origins=['https://cockdex.test.ts.net'];d.querySelector('.settings-check').click();await tick();
    assert(download.hidden&&!download.hasAttribute('href'),'old native cannot silently use same-origin APK without DownloadListener');
    assert(d.querySelector('.settings-note').textContent.includes('Chưa có địa chỉ tải'));
    assert(!d.querySelector('.settings-manual-update').hidden);assert.equal(d.querySelector('.settings-manual-update input').value,'https://cockdex.test.ts.net/download/Cockdex-android.apk');
    origins=['http://192.168.1.112:8765'];release={...release,latest:'0.1.19',available:false,android_url:'https://github.com/riseongamestudio/Cockdex/releases/download/v0.1.19/Cockdex-android.apk'};
    d.querySelector('.settings-check').click();await tick();assert(download.href.includes('github.com/riseongamestudio/Cockdex/releases/download/v0.1.19/'),'GitHub Releases is primary even when PC also has a newer internal APK');
    release={...release,latest:'0.1.20',android_url:'https://github.com/riseongamestudio/Cockdex/releases/download/v0.1.20/Cockdex-android.apk'};
    d.querySelector('.settings-check').click();await tick();assert(download.href.includes('github.com/riseongamestudio/Cockdex/releases/download/v0.1.20/'),'same-version local APK never takes precedence over GitHub');
    local={available:false};d.querySelector('.settings-check').click();await tick();assert(download.href.includes('github.com'),'release compared against phone016, even though backend020 reports available=false');
    local={available:true,version:'0.1.21',version_code:22,sha256:'invalid',size:1,download_path:'/download/Cockdex-android.apk'};release={...release,latest:'0.1.16'};
    d.querySelector('.settings-check').click();await tick();assert(download.hidden&&!settings.classList.contains('has-update'),'invalid local manifest cannot advertise APK');
   }else if(ua.includes('/0.1.20')){
    assert(version.textContent.includes('0.1.20'));assert(download.hidden&&!settings.classList.contains('has-update'),'current native020 is not downgraded to GitHub016');
    local={...local,version:'0.1.21',version_code:22};d.querySelector('.settings-check').click();await tick();assert.equal(download.href,'cockdex://external?url='+encodeURIComponent('https://cockdex.test.ts.net/download/Cockdex-android.apk'),'native020 supported external-browser route preserves the actual link gesture');assert(!download.hasAttribute('target'));
   }else{
    assert(!calls.includes('/api/android-update')&&!calls.includes('/api/control/connection-info'),'ordinary browsers and PC do not use native APK path');
    assert(!settings.classList.contains('has-update'));
    if(ua.includes('Android')){assert(!download.hidden&&status.textContent.includes('có sẵn để tải'));assert.equal(version.textContent,'Cockdex Web · Android');}
    else assert(download.hidden);
   }
  }finally{dom.window.close();}
 }
}
async function agentPanel(){
 const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
 const child='00000000-0000-0000-0000-000000000011',nested='00000000-0000-0000-0000-000000000012';
 const {dom,w}=setup(true);
 try{
  let release,fail=false;const gate=new Promise(resolve=>release=resolve),calls=[];
  let state={thread_id:ids.a,agents:[{id:child,parent_id:ids.a,name:'Halley',agent_path:'/root/review',role:'reviewer',status:'running',title:'Review the release',depth:1},{id:nested,parent_id:child,name:'Kepler',status:'unknown',depth:2}],truncated:false};
  w.fetch=async url=>{
   if(url.startsWith('/api/control/agents?')){calls.push(url);await gate;if(fail)return{ok:false,status:503};const id=new URL(url,w.location.href).searchParams.get('thread_id');return{ok:true,json:async()=>id===ids.a?structuredClone(state):{thread_id:id,agents:[],parent:{id:ids.a,title:'Build release'},truncated:false}};}
   if(url.startsWith('/api/session?')){const id=new URL(url,w.location.href).searchParams.get('id');return{ok:true,json:async()=>({session:{id,title:'Backend title',cwd:'D:/Project',status:'idle'},history_entries:[],timeline:[],requests:[],history_more:false})};}
   return{ok:true,json:async()=>({})};
  };
  const d=w.document,data=structuredClone(base);data.sessions.push({id:child,title:'Child normal card must stay hidden',parent_id:ids.a,source:'subagent',status:'running',last_activity:now});w.chatShell.update(data);
  w.chatShell.choose(ids.a);const parentKey=w.history.state.cockdexNav.key;
  assert(!d.getElementById('shell-action-tab-agents').hidden);assert(d.querySelector('#shell-agent-panel > .settings-note').textContent.includes('Đang tải'));
   assert.equal(calls.length,0,'selecting a conversation does not load a hidden Agent panel');
   d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-agents').click();release();await tick();await tick();
  assert.equal(d.getElementById('shell-action-tab-agents').textContent,'Agent 2');assert.equal(d.querySelectorAll('#overview-collection [data-session="'+child+'"],.chat-list-row[data-session="'+child+'"]').length,0);
  if(!d.getElementById('shell-agents-dialog').open)d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-agents').click();await tick();assert(d.getElementById('shell-agents-dialog').open);assert.equal(d.querySelectorAll('.shell-agent-row').length,2);
  const row=d.querySelector('[data-agent="'+child+'"]');assert(row.textContent.includes('Halley')&&row.textContent.includes('Đang chạy')&&!row.textContent.includes('/root/review'));
  assert(d.querySelector('[data-agent="'+nested+'"]').textContent.includes('Chưa rõ trạng thái'),'unknown status is honest');
  const sameRow=row;state.agents[0].status='done';if(!d.getElementById('shell-agents-dialog').open)d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-agents').click();await tick();assert.equal(d.querySelector('[data-agent="'+child+'"]'),sameRow,'refresh preserves focused row DOM');assert(row.textContent.includes('Hoàn thành'));
  row.click();await tick();await tick();assert.equal(w.T.getSelected(),child);assert.equal(d.getElementById('shell-chat-title').textContent,'Halley','child metadata works outside the global known/filter list');assert(!d.querySelector('.shell-agent-context').hidden);assert.equal(d.querySelectorAll('.chat-list-row[data-session="'+child+'"]').length,0);
  assert(!d.getElementById('shell-agents-dialog').open);assert.notEqual(w.history.state.cockdexNav.key,parentKey);
  w.history.back();await navigationIdle(w);await tick();assert.equal(w.T.getSelected(),ids.a,'Back from opened child returns directly to parent, not agents overlay');assert.equal(w.history.state.cockdexNav.key,parentKey);
  if(!d.getElementById('shell-agents-dialog').open)d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-agents').click();await tick();assert(d.getElementById('shell-agents-dialog').open);
  assert(w.CockdexNavigation.back());await navigationIdle(w);assert(!d.getElementById('shell-agents-dialog').open,'native Back dismisses Agent panel only');assert.equal(w.T.getSelected(),ids.a);
  // A fresh child can also return through the explicit parent affordance.
  if(!d.getElementById('shell-agents-dialog').open)d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-agents').click();await tick();d.querySelector('[data-agent="'+child+'"]').click();await tick();await tick();
  d.querySelector('.shell-agent-context button').click();await tick();assert.equal(w.T.getSelected(),ids.a);
  fail=true;if(!d.getElementById('shell-agents-dialog').open)d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-agents').click();await tick();assert(d.querySelector('#shell-agent-panel > .settings-note').textContent.includes('Chưa tải được'));assert(!d.querySelector('#shell-agents-dialog .settings-check').hidden);
  fail=false;state.agents=[];d.querySelector('#shell-agents-dialog .settings-check').click();await tick();assert(d.querySelector('#shell-agent-panel > .settings-note').textContent.includes('Chưa có agent'));assert.equal(d.querySelectorAll('.shell-agent-row').length,0);
  assert(calls.every(url=>url.includes('thread_id=')));
 }finally{dom.window.close();}
}
async function agentPollingVisibilityRegression(){
 const tick=()=>new Promise(resolve=>setTimeout(resolve,0)),{dom,w}=setup(true);
 try{
  const d=w.document,requests=[],scheduled=new Map();let hidden=false,nextTimer=1000000;
  Object.defineProperty(d,'hidden',{configurable:true,get:()=>hidden});
  const timeout=w.setTimeout.bind(w),clear=w.clearTimeout.bind(w);
  w.setTimeout=(fn,ms,...args)=>{if(fn.name==='loadAgents'&&ms===5000){const id=++nextTimer;scheduled.set(id,fn);return id;}return timeout(fn,ms,...args);};
  w.clearTimeout=id=>{if(scheduled.has(id))scheduled.delete(id);else if(id<1000000)clear(id);};
  w.fetch=(url,options={})=>{
   const query=new URL(url,w.location),id=query.searchParams.get('thread_id');
   if(query.pathname==='/api/control/agents')return new Promise(resolve=>requests.push({id,signal:options.signal,reply:agents=>resolve({ok:true,json:async()=>({thread_id:id,agents})})}));
   return new Promise(()=>{});
  };
  const child='00000000-0000-0000-0000-000000000011',rows=(id,name)=>[{id:child,parent_id:id,name,status:'running'}];
  const dialog=d.getElementById('shell-agents-dialog'),agents=d.getElementById('shell-action-tab-agents'),info=d.getElementById('shell-action-tab-info'),status=d.getElementById('shell-chat-info');
  const close=async()=>{d.querySelector('[aria-label="Đóng trạng thái hội thoại"]').click();await navigationIdle(w);};
  const visibility=value=>{hidden=value;d.dispatchEvent(new w.Event('visibilitychange'));};
  const fire=()=>{assert.equal(scheduled.size,1);const [id,fn]=[...scheduled][0];scheduled.delete(id);fn();return fn;};
  w.chatShell.update(structuredClone(base));w.chatShell.choose(ids.a);visibility(false);
  assert.equal(requests.length,0,'closed Agent panel does not fetch on selection or resume');
  status.click();assert(dialog.open);assert.equal(requests.length,0,'Info tab does not fetch agents');
  agents.click();assert.equal(requests.length,1);info.click();assert(requests[0].signal.aborted,'tab hide aborts in-flight transport');
  requests[0].reply(rows(ids.a,'Stale tab response'));await tick();
  assert(!dialog.textContent.includes('Stale tab response'));assert.equal(scheduled.size,0);
  agents.click();assert.equal(requests.length,2);requests[1].reply(rows(ids.a,'Fresh A'));await tick();assert(dialog.textContent.includes('Fresh A'));assert.equal(scheduled.size,1);
  const canceledTick=[...scheduled.values()][0];info.click();assert.equal(scheduled.size,0);canceledTick();assert.equal(requests.length,2,'a late timer cannot fetch for a hidden tab');
  agents.click();assert.equal(requests.length,3);await close();assert(requests[2].signal.aborted,'closing aborts the current request');
  requests[2].reply(rows(ids.a,'Stale close response'));await tick();assert(!dialog.textContent.includes('Stale close response'));assert.equal(scheduled.size,0);visibility(false);assert.equal(requests.length,3);
  status.click();agents.click();assert.equal(requests.length,4,'reopening refreshes instead of relying on cached data');requests[3].reply(rows(ids.a,'Fresh A'));await tick();
  const hiddenTick=[...scheduled.values()][0];visibility(true);assert.equal(scheduled.size,0);hiddenTick();assert.equal(requests.length,4,'hidden document cannot fetch through a canceled tick');
  visibility(false);assert.equal(requests.length,5,'visible active tab refreshes on resume');visibility(true);assert(requests[4].signal.aborted);requests[4].reply(rows(ids.a,'Stale hidden response'));await tick();assert(!dialog.textContent.includes('Stale hidden response'));
  visibility(false);assert.equal(requests.length,6);requests[5].reply(rows(ids.a,'Fresh A'));await tick();
  fire();assert.equal(requests.length,7,'one visible periodic tick makes exactly one request');
  w.chatShell.choose(ids.b);assert.equal(requests.length,8);assert(requests[6].signal.aborted,'selection change aborts old-thread request');assert.equal(requests[7].id,ids.b);
  requests[6].reply(rows(ids.a,'Poisoned old A'));requests[7].reply(rows(ids.b,'Fresh B'));await tick();
  assert(dialog.textContent.includes('Fresh B'));assert(!dialog.textContent.includes('Poisoned old A'));assert.equal(scheduled.size,1,'only the current request rearms polling');
  w.chatShell.choose(ids.a);assert.equal(requests.length,9);assert(dialog.textContent.includes('Fresh A'),'late old-thread response must not poison cached A');assert(!dialog.textContent.includes('Poisoned old A'));
  await close();assert(requests[8].signal.aborted);requests[8].reply(rows(ids.a,'Stale final close'));await tick();
  // Parent navigation consumes existing indexed/detail metadata, not a hidden
  // agent request. Normal parent→agent row navigation is covered above.
  const deep='00000000-0000-0000-0000-000000000099',count=requests.length;w.chatShell.choose(deep);
  w.chatShell.detailRendered({id:deep,title:'Indexed child',parent_id:ids.a,agent_path:'/root/child',status:'idle'});
  assert(!d.querySelector('.shell-agent-context').hidden);d.querySelector('.shell-agent-context button').click();assert.equal(w.T.getSelected(),ids.a);assert.equal(requests.length,count,'parent affordance works without closed-panel requests');
  // A minimal catalog/controller projection can know the child before the
  // richer indexed detail supplies its parent. Do not let the former mask it.
  const detailChild='00000000-0000-0000-0000-000000000098',catalog=structuredClone(base);catalog.sessions.push({id:detailChild,title:'Known child without parent',status:'idle'});
  w.chatShell.update(catalog);w.chatShell.choose(detailChild);assert(d.querySelector('.shell-agent-context').hidden,'previous child detail cannot bleed into a different selection');
  w.chatShell.detailRendered({id:detailChild,title:'Verified child detail',parent_id:ids.a,agent_path:'/root/known-child',status:'idle'});
  assert(!d.querySelector('.shell-agent-context').hidden,'same-ID detail parent survives a minimal known-session projection');
  d.querySelector('.shell-agent-context button').click();assert.equal(w.T.getSelected(),ids.a);assert.equal(requests.length,count);
  w.chatShell.choose(detailChild);w.chatShell.detailRendered({id:ids.b,parent_id:ids.a,status:'idle'});assert(d.querySelector('.shell-agent-context').hidden,'detail for another ID cannot provide the current parent');
 }finally{dom.window.close();}
}
function filteredEmptyStateRegression(){
 const {dom,w}=setup();
 try{
  const d=w.document;w.fetch=()=>new Promise(()=>{});w.eval(fs.readFileSync(root+'chat-filters.js','utf8'));
  Object.assign(w.T.settings,{status:'all',source:'all',search:''});
  const emptyData={...structuredClone(base),sessions:[],loading_sessions:0};w.chatShell.update(emptyData);
  const empty=d.querySelector('#collection>.empty');assert.equal(empty.textContent,'Chưa có hội thoại.');
  w.chatShell.update({...emptyData,loading_sessions:2});assert.equal(empty.textContent,'Đang đọc danh sách hội thoại…');
  w.T.settings.status='idle';w.chatShell.update(structuredClone(base));assert.equal(empty.textContent,'Không có hội thoại khớp bộ lọc.','valid status filter does not claim existing chats are absent');
  w.T.settings.status='all';w.T.settings.source='cli';const desktopOnly={...structuredClone(base),sessions:[base.sessions[2]]};w.chatShell.update(desktopOnly);assert.equal(empty.textContent,'Không có hội thoại khớp bộ lọc.','source filtering can exclude all known sessions');
  w.T.settings.source='all';w.T.settings.search='missing conversation';w.chatShell.update(structuredClone(base));assert.equal(empty.textContent,'Không có hội thoại khớp bộ lọc.');
  w.T.settings.search='';w.chatShell.update(structuredClone(base));const project=d.getElementById('chat-filter-project');project.value='value:d:/other';project.dispatchEvent(new w.Event('change',{bubbles:true}));
  w.chatShell.update({...structuredClone(base),sessions:[base.sessions[0]]});assert.equal(empty.textContent,'Không có hội thoại khớp bộ lọc.','identity filter keeps honest empty wording');
  assert.equal(d.querySelector('#collection>.empty'),empty,'the empty-state node survives every case');
  const observer=new w.MutationObserver(()=>{});observer.observe(d.getElementById('collection'),{attributes:true,childList:true,subtree:true,characterData:true});
  w.chatShell.update({...structuredClone(base),sessions:[base.sessions[0]]});assert.equal(observer.takeRecords().length,0,'unchanged sidebar empty state has zero DOM churn');observer.disconnect();
 }finally{dom.window.close();}
}
async function platformUpdateRegressions(){
 const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
 const github=(tag,file)=>'https://github.com/riseongamestudio/Cockdex/releases/download/v'+tag+'/'+file;
 for(const scenario of [
  {ua:'Android CockdexAndroid/0.1.20',android:'0.1.21',windows:'0.1.22',pcAvailable:false,update:true,tag:'0.1.21'},
  {ua:'Android CockdexAndroid/0.1.21',android:'0.1.21',windows:'0.1.22',pcAvailable:true,update:false},
  {ua:'Android CockdexAndroid/0.1.20',android:null,windows:'0.1.22',pcAvailable:true,update:false},
  {ua:'Android CockdexAndroid/0.1.20',android:'0.1.21+build.2',windows:'0.1.22',pcAvailable:false,update:true,tag:'0.1.21+build.2'},
  {ua:'Android CockdexAndroid/0.1.20+build.1',android:'0.1.20+build.2',windows:'0.1.22',pcAvailable:true,update:false},
  {ua:'Android CockdexAndroid/0.1.21-beta.2',android:'0.1.21-beta.10',windows:'0.1.22',pcAvailable:false,update:true,tag:'0.1.21-beta.10'},
  {ua:'Android CockdexAndroid/0.1.21-beta.10',android:'0.1.21-beta.2',windows:'0.1.22',pcAvailable:true,update:false},
  {ua:'Android CockdexAndroid/0.1.20',android:'0.1.21-beta.01',windows:'0.1.22',pcAvailable:true,update:false},
  {ua:'Android Chrome/130',android:'0.1.21',windows:'0.1.22',pcAvailable:true,update:false,web:true,tag:'0.1.21'},
  {ua:'Windows',android:'0.1.25',windows:'0.1.22',pcAvailable:true,update:true,tag:'0.1.22'},
 ]){
  const {dom,w}=setup(true,'https://cockdex.test.ts.net/',scenario.ua);
  try{
   const state={current:'0.1.20',latest:'0.1.99',available:scenario.pcAvailable,checking:false,last_checked:123,
    windows_latest:scenario.windows,android_latest:scenario.android,
    windows_url:scenario.windows?github(scenario.windows,'Cockdex-windows-x64.zip'):null,
    android_url:scenario.android?github(scenario.android,'Cockdex-android.apk'):null};
   w.fetch=async url=>({ok:true,json:async()=>url==='/api/android-update'?{available:false}:url==='/api/control/connection-info'?{origins:[]}:state});
   const d=w.document,settings=d.getElementById('shell-settings');settings.click();await tick();
   const download=d.querySelector('.settings-download'),status=d.querySelector('.settings-status');
   assert.equal(settings.classList.contains('has-update'),scenario.update,JSON.stringify(scenario));
   assert.equal(download.hidden,!(scenario.update||scenario.web),JSON.stringify(scenario));
   if(scenario.tag){assert(decodeURIComponent(download.getAttribute('href')).includes('/v'+scenario.tag+'/'));assert(!status.textContent.includes('0.1.99'),'global/newer other-platform version cannot leak into this platform status');}
   if(scenario.android===null)assert(status.textContent.includes('Chưa có bản Android có thể tải'));
   if(scenario.web){assert.equal(d.querySelector('.settings-version').textContent,'Cockdex Web · Android');assert(status.textContent.includes('có sẵn để tải'));}
  }finally{dom.window.close();}
 }
}
async function threadToolsRegression(){
 const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
 const {dom,w}=setup(true);
 try{
  const d=w.document;let timerReply,timerFail=false;const gate=new Promise(resolve=>timerReply=resolve),calls=[];
  w.fetch=async url=>{calls.push(url);const id=new URL(url,w.location.href).searchParams.get('thread_id');
   if(url.includes('/thread-timers')){await gate;if(timerFail)return{ok:false,status:503};return{ok:true,json:async()=>({thread_id:id,timers:id===ids.a?[{id:'private-id',name:'Theo dõi build',status_label:'Đang bật',schedule_label:'Mỗi ngày lúc 09:00',next_due_at:1900000000}]:[],read_only:true})};}
   if(url.includes('/agents'))return{ok:true,json:async()=>({thread_id:id,agents:[]})};
   if(url.includes('/api/requests'))return{ok:true,json:async()=>({requests:[{timestamp:now,account:'tk1',account_title:'Actual account',model:'gpt-test',total_tokens:12,input_tokens:8,output_tokens:4,cached_tokens:2,latency_ms:30,http_status:200}],offset:0,limit:50,request_total:525,has_more:true})};
   return{ok:true,json:async()=>({})};
  };
  const data=structuredClone(base);data.sessions[0].requests=525;w.chatShell.update(data);w.chatShell.choose(ids.a);await tick();
  assert.equal(d.getElementById('shell-new-mobile'),null,'Chat header has no New action');assert(d.getElementById('shell-new')&&d.getElementById('shell-welcome-new'));
  assert.equal(d.querySelector('.shell-chat-actions'),null,'One header entry replaces the action row');const status=d.getElementById('shell-chat-info');assert.equal(status.textContent,'');assert.equal(status.querySelectorAll('svg circle').length,3);assert.equal(status.getAttribute('aria-label'),'Trạng thái hội thoại');status.click();assert(!d.getElementById('shell-info-panel').hidden);assert.equal(d.querySelectorAll('.shell-action-tabs [role=tab]').length,4);assert(d.getElementById('shell-info-panel').textContent.includes('D:/Project'));assert.equal(d.querySelector('.shell-info-dialog'),null);
  d.getElementById('shell-action-tab-timers').click();assert(d.getElementById('shell-agents-dialog').open);assert(d.getElementById('shell-timer-panel').textContent.includes('Đang tải lịch'));
  const stateKey=w.history.state.cockdexNav.key;timerReply();await tick();await tick();assert(d.getElementById('shell-timer-panel').textContent.includes('Theo dõi build'));assert(!d.getElementById('shell-timer-panel').textContent.includes('private-id'));assert(d.getElementById('shell-action-tab-timers').textContent.includes('1'));
  d.getElementById('shell-action-tab-requests').click();await tick();assert.equal(w.history.state.cockdexNav.key,stateKey,'Switching tabs adds no Back step');assert(!d.getElementById('shell-request-panel').hidden);assert(d.querySelector('.shell-request-history table').textContent.includes('tk1'));assert(d.querySelector('.shell-request-history td:nth-child(4)').title.includes('Cache: 2'));assert(d.querySelector('.shell-request-history .pager').textContent.includes('525'));
  assert(w.CockdexNavigation.back());await navigationIdle(w);assert(!d.getElementById('shell-agents-dialog').open);assert.equal(w.T.getSelected(),ids.a);
  w.chatShell.choose(ids.b);await tick();d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-timers').click();await tick();assert(d.getElementById('shell-timer-panel').textContent.includes('Chưa có lịch'));assert(!d.getElementById('shell-timer-panel').textContent.includes('Theo dõi build'));
  timerFail=true;d.querySelector('#shell-timer-panel .settings-check').click();await tick();assert(d.getElementById('shell-timer-panel').textContent.includes('Chưa tải được lịch'));
  assert(calls.some(url=>url.includes('/api/control/thread-timers?thread_id='+ids.a)));
  let stopCalls=0,stopState={thread_id:ids.b,available:true,disabled:false,state:''};
  w.monitorControl.agentStopState=()=>stopState;w.monitorControl.requestAgentStop=async()=>{stopCalls++;stopState={...stopState,disabled:true,state:'routed'};};
  d.getElementById('shell-action-tab-info').click();const stopAction=d.querySelector('.shell-agent-info-actions button');assert(!stopAction.parentElement.hidden);stopAction.click();await tick();assert.equal(stopCalls,1);assert(stopAction.disabled);assert(stopAction.parentElement.textContent.includes('chưa xác nhận agent đã dừng'));assert(!d.querySelector('.control-agent-parent-route .control-parent-stop'),'Stop is in Status, never the composer route pill');stopState={...stopState,thread_id:ids.a};d.getElementById('shell-action-tab-info').click();assert(stopAction.parentElement.hidden,'another selected controller cannot expose this chat stop action');
 }finally{dom.window.close();}
}
async function requestPanelRaceRegression(){
 const tick=()=>new Promise(resolve=>setTimeout(resolve,0)),{dom,w}=setup(true);
 try{
  const d=w.document;let stalePage,pageFailure=false;
  const page=(account,offset=0)=>({requests:[{account,model:'gpt-test',timestamp:now,total_tokens:1,latency_ms:1}],offset,limit:1,request_total:2,has_more:offset===0});
  w.fetch=async url=>{const parsed=new URL(url,w.location.href),id=parsed.searchParams.get('thread_id')||parsed.searchParams.get('id');
   if(parsed.pathname==='/api/requests'){
    if(parsed.searchParams.get('offset')==='1'){
     if(pageFailure)return{ok:false,status:503,json:async()=>({error:'Không tải được trang thử'})};
     return new Promise(resolve=>stalePage=()=>resolve({ok:true,json:async()=>page('STALE OLD CHAT',1)}));
    }return{ok:true,json:async()=>page(id===ids.a?'ACCOUNT A':'ACCOUNT B')};
   }return{ok:true,json:async()=>parsed.pathname.includes('/agents')?{thread_id:id,agents:[]}: {}};
  };
  w.chatShell.update(structuredClone(base));w.chatShell.choose(ids.a);await tick();d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-requests').click();await tick();
  assert(d.querySelector('.shell-request-history').textContent.includes('ACCOUNT A'));
  d.querySelector('.shell-request-history .pager button:last-child').click();await tick();assert.equal(d.querySelector('.shell-request-history').getAttribute('aria-busy'),'true');
  w.chatShell.choose(ids.b);await tick();await navigationIdle(w);d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-requests').click();await tick();
  assert(d.querySelector('.shell-request-history').textContent.includes('ACCOUNT B'));stalePage();await tick();
  assert(!d.querySelector('.shell-request-history').textContent.includes('STALE OLD CHAT'));
  pageFailure=true;d.querySelector('.shell-request-history .pager button:last-child').click();await tick();
  assert(d.getElementById('shell-request-panel').textContent.includes('Không tải được trang thử'));assert(!d.querySelector('#shell-request-panel .settings-check').disabled);
 }finally{dom.window.close();}
}
async function agentViewOptionsRegression(){
 const tick=()=>new Promise(resolve=>setTimeout(resolve,0)),parent='00000000-0000-0000-0000-000000000021',nested='00000000-0000-0000-0000-000000000022',sibling='00000000-0000-0000-0000-000000000023';
 const rows=[{id:parent,parent_id:ids.a,name:'Zulu',status:'idle',agent_path:'/root/zulu',depth:1},{id:nested,parent_id:parent,name:'Alpha',status:'running',agent_path:'/root/zulu/alpha',depth:2},{id:sibling,parent_id:ids.a,name:'Beta',status:'done',agent_path:'/root/beta',depth:1}];
 const storage='cockdex-agent-view-options';let saved;
 for(const mobile of [true,false]){
  const {dom,w}=setup(mobile);try{
   const d=w.document;w.fetch=async url=>({ok:true,json:async()=>url.includes('/agents?')?{thread_id:ids.a,agents:structuredClone(rows)}:{}});w.chatShell.update(structuredClone(base));w.chatShell.choose(ids.a);await tick();
   const chatKey=w.history.state.cockdexNav.key;d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-agents').click();await tick();
   const dialog=d.getElementById('shell-agents-dialog'),list=d.querySelector('.shell-agent-list'),options=d.querySelector('.shell-agent-options .view-options'),button=options.querySelector('.view-options-filter'),panel=d.getElementById(button.getAttribute('aria-controls'));
   const visible=()=>[...list.querySelectorAll('[data-agent]')].map(n=>n.dataset.agent),change=(key,value)=>{const el=d.getElementById('agent-option-'+key);el.value=value;el.dispatchEvent(new w.Event(key==='search'?'input':'change',{bubbles:true}));};
   assert.deepEqual(visible(),[sibling,parent,nested],'Sibling sort keeps nested Alpha after actual parent Zulu');
   const panelSort=d.getElementById('agent-panel-sort'),panelDirection=d.getElementById('agent-panel-direction');assert.equal(panelSort.closest('dialog'),panel);assert.equal(panelSort.parentElement.firstChild.textContent,'Sắp xếp');assert.equal(panelDirection.parentElement.firstChild.textContent,'Thứ tự');assert.deepEqual([...panelDirection.options].map(o=>o.textContent),['Tăng dần','Giảm dần']);panelSort.value='status';panelSort.dispatchEvent(new w.Event('change'));assert.equal(d.getElementById('agent-option-sort').value,'status');panelSort.value='name';panelSort.dispatchEvent(new w.Event('change'));panelDirection.value='desc';panelDirection.dispatchEvent(new w.Event('change'));assert.deepEqual(visible(),[parent,nested,sibling]);panelDirection.value='asc';panelDirection.dispatchEvent(new w.Event('change'));assert.deepEqual(visible(),[sibling,parent,nested]);
   const original=d.querySelector('[data-agent="'+parent+'"]');for(let n=0;n<3;n++)w.chatShell.update(structuredClone(base));assert.equal(d.querySelector('[data-agent="'+parent+'"]'),original,'Poll preserves agent row identity');
   assert.equal(mutations(w,()=>{for(let n=0;n<3;n++)w.chatShell.update(structuredClone(base));}).length,0,'Unchanged polling causes no agent option/row churn');
   d.getElementById('agent-option-direction').click();assert.deepEqual(visible(),[parent,nested,sibling],'Descending reverses siblings without lifting a child above its parent');d.getElementById('agent-option-direction').click();change('view','cards');change('density','compact');change('sort','status');d.getElementById('agent-option-direction').click();assert(visible().indexOf(parent)<visible().indexOf(nested));
   change('search','Alpha');assert.deepEqual(visible(),[parent,nested]);assert(original.classList.contains('is-filter-context'));assert.equal(options.querySelector('.view-options-count').textContent,'1 / 3');
   change('search','');change('status','done');assert.deepEqual(visible(),[sibling]);change('status','running');change('search','Alpha');saved=w.localStorage.getItem(storage);assert.equal(JSON.parse(saved).view,'cards');
   const statusKey=w.history.state.cockdexNav.key;dialog.scrollTop=133;button.focus();button.click();assert(dialog.open&&panel.open,'Shared options nests above status without closing it');assert.equal(w.history.state.cockdexNav.parentOverlay,'agents');assert.notEqual(w.history.state.cockdexNav.key,statusKey);
   assert(w.CockdexNavigation.back());await navigationIdle(w);assert(dialog.open&&!panel.open);assert.equal(w.history.state.cockdexNav.key,statusKey);assert.equal(dialog.scrollTop,133);assert.equal(d.activeElement,button);assert(!d.getElementById('shell-agent-panel').hidden);
   const forwardDone=new Promise(resolve=>w.addEventListener('popstate',resolve,{once:true}));w.history.forward();await forwardDone;await navigationIdle(w);assert(dialog.open&&panel.open,'Forward restores nested options above its status parent');assert(w.CockdexNavigation.back());await navigationIdle(w);assert(dialog.open&&!panel.open);
   button.click();panel.dispatchEvent(new w.KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));await navigationIdle(w);assert(dialog.open&&!panel.open);assert.equal(d.activeElement,button);
   button.click();panel.getBoundingClientRect=()=>({left:10,top:10,right:200,bottom:300});panel.dispatchEvent(new w.MouseEvent('click',{clientX:0,clientY:0,bubbles:true}));await navigationIdle(w);assert(dialog.open&&!panel.open);
   assert(w.CockdexNavigation.back());await navigationIdle(w);assert(!dialog.open);assert.equal(w.history.state.cockdexNav.key,chatKey);assert.equal(w.T.getSelected(),ids.a);
  }finally{dom.window.close();}
 }
 for(const [raw,valid]of [[saved,true],[JSON.stringify({view:'<img>',density:'dense',sort:'updated',direction:'sideways',status:'bogus',search:3}),false]]){
  const {dom,w}=setup(true,'http://127.0.0.1:8765/','',{[storage]:raw});try{
   const d=w.document;w.fetch=async url=>({ok:true,json:async()=>url.includes('/agents?')?{thread_id:ids.a,agents:rows}:{}});w.chatShell.update(structuredClone(base));w.chatShell.choose(ids.a);await tick();d.getElementById('shell-chat-info').click();d.getElementById('shell-action-tab-agents').click();await tick();
   assert.equal(d.getElementById('agent-option-view').value,valid?'cards':'list');assert.equal(d.getElementById('agent-option-density').value,valid?'compact':'normal');assert.equal(d.getElementById('agent-option-sort').value,valid?'status':'name');assert.equal(d.getElementById('agent-option-search').value,valid?'Alpha':'');assert.equal(d.getElementById('agent-option-status').value,valid?'running':'');
   assert.equal(d.querySelectorAll('.shell-agent-row').length,valid?2:3);
  }finally{dom.window.close();}
 }
}
async function notificationPreferences(){
 const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
 for(const android of [false,true]){
  const {dom,w,deliver}=setup(android,'http://127.0.0.1:8765/',android?'Android CockdexAndroid/0.1.21 CockdexNotifications/1':'Windows');
  try{
   let saved={questions:android,completions:android},release,fail=false;const reads=[],patches=[];
   w.fetch=async()=>({ok:true,json:async()=>({})});
   w.monitorControl.notificationSettings=async patch=>{
    if(patch){patches.push(structuredClone(patch));await new Promise(resolve=>{release=resolve;});if(fail)throw new Error('Không lưu được lựa chọn.');saved={...saved,...patch};}
    else reads.push(true);
    return structuredClone(saved);
   };
   const request={key:'keep-request',thread_id:ids.c,state:'pending',method:'item/tool/requestUserInput'};
   deliver({threads:[{id:ids.c,title:'Waiting question',messages:[]}],pending:[request]});
   const pendingRow=w.document.querySelector(`[data-session="${ids.c}"]`);
   const open=()=>w.document.getElementById('shell-settings').click(),close=()=>w.document.querySelector('[aria-label="Đóng cài đặt"]').click();
   open();
   const section=w.document.querySelector('.settings-notifications'),status=section.querySelector('[role=status]');
   const questions=section.querySelector('#settings-notifications-questions'),completions=section.querySelector('#settings-notifications-completions');
   assert(questions.disabled&&completions.disabled,'controls wait for authenticated server preferences');
   assert.equal(section.getAttribute('aria-busy'),'true');await tick();
   assert.equal(questions.checked,android);assert.equal(completions.checked,android,'server supplies platform defaults');
   assert.equal(questions.getAttribute('role'),'switch');assert.equal(questions.getAttribute('aria-checked'),String(android));
   assert.equal(questions.labels[0].textContent,'Câu hỏi và yêu cầu duyệt');
   assert.equal(completions.labels[0].textContent,'Hoàn thành tác vụ');
   assert.equal(section.getAttribute('aria-labelledby'),'settings-notifications-title');
   if(android){const link=section.querySelector('a');assert.equal(link.textContent,'Quyền thông báo của hệ thống');assert.equal(link.href,'cockdex://settings/notifications');}
   questions.click();assert(questions.disabled&&completions.disabled);assert.equal(status.textContent,'Đang lưu…');
   assert.deepEqual(patches.at(-1),{questions:!android});release();await tick();
   assert.equal(questions.checked,!android);assert.equal(completions.checked,android,'question preference is independent');
   completions.click();assert.deepEqual(patches.at(-1),{completions:!android});release();await tick();
   assert.equal(questions.checked,!android);assert.equal(completions.checked,!android);
   fail=true;questions.click();release();await tick();
   assert.equal(questions.checked,!android,'failed write restores last server-saved value');
   assert.equal(completions.checked,!android);assert(status.textContent.includes('Không lưu được'));assert(!questions.disabled);
   assert.equal(w.document.querySelector(`[data-session="${ids.c}"]`),pendingRow,'notification switches do not remove pending question badges');
   assert(pendingRow.textContent.includes('Cần trả lời'));
   saved={questions:android,completions:!android};close();await navigationIdle(w);open();await tick();
   assert.equal(reads.length,2,'reopen reads current server state instead of localStorage');
   assert.equal(questions.checked,android);assert.equal(completions.checked,!android);
  }finally{dom.window.close();}
 }
 const {dom,w}=setup();
 try{
  w.fetch=async()=>({ok:true,json:async()=>({})});
  w.monitorControl.notificationSettings=async()=>{throw new Error('Chưa kết nối thiết bị.');};
  const open=w.document.getElementById('shell-settings');open.click();await tick();
  const section=w.document.querySelector('.settings-notifications');
  assert(section.textContent.includes('Chưa kết nối thiết bị.'));
  assert([...section.querySelectorAll('input')].every(input=>input.disabled),'failed first read must not turn guessed defaults into writable preferences');
  w.document.querySelector('[aria-label="Đóng cài đặt"]').click();
  await navigationIdle(w);
  w.monitorControl.notificationSettings=async()=>({questions:true,completions:false});open.click();await tick();
  assert.equal(section.querySelector('#settings-notifications-questions').checked,true);
  assert.equal(section.querySelector('#settings-notifications-completions').checked,false);
  assert([...section.querySelectorAll('input')].every(input=>!input.disabled),'reopen retries the server after a failed read');
 }finally{dom.window.close();}
}
async function navigationTransitions(){
 const move=async(w,direction)=>{const changed=new Promise(resolve=>w.addEventListener('popstate',resolve,{once:true}));w.history[direction]();await changed;await navigationIdle(w);};
 for(const mode of ['wall','rows']){
  const {dom,w}=setup(true);
  try{
   const d=w.document;
   w.fetch=async url=>({ok:true,json:async()=>new URL(url,w.location).pathname==='/api/session'?{session:{id:new URL(url,w.location).searchParams.get('id'),title:'Loaded detail',status:'done',accounts:[]},history_entries:[],history_before:0,history_version:'v1',entries_seen:0,tool_count:0,requests:[]}:({})});
   w.eval(fs.readFileSync(root+'chat-filters.js','utf8'));w.chatShell.update(structuredClone(base));
   Object.assign(w.T.settings,{view:mode,density:'medium',source:'all',search:'Build',sort:'title'});
   for(const name of ['view','density','source','search','sort'])d.getElementById(name).value=w.T.settings[name];
   d.getElementById('view').dispatchEvent(new w.Event('change',{bubbles:true}));
   const project=d.getElementById('chat-filter-project');project.value='value:d:/project';project.dispatchEvent(new w.Event('change',{bubbles:true}));
   const overview=d.getElementById('overview-workspace'),scroller=overview.querySelector('.overview-content'),list=overview.querySelector('.overview-list'),card=overview.querySelector(`[data-session="${ids.a}"]`);
   assert(card);scroller.scrollTop=327;overview.scrollTop=77;list.scrollTop=91;const feed=card.querySelector('.feed');if(feed)feed.scrollTop=43;
   const initialLength=w.history.length;card.click();await navigationIdle(w);
   assert(overview.hidden);assert.equal(w.history.length,initialLength+1);assert.equal(w.location.hash,'#s='+ids.a);
   await move(w,'back');
   assert(!overview.hidden,`${mode}: actual browser Back restores all sessions`);assert.equal(overview.dataset.view,mode);
   assert.equal(w.T.settings.source,'all');assert.equal(w.T.settings.search,'Build');assert.equal(w.T.settings.sort,'title');
   assert.equal(project.value,'value:d:/project');assert.equal(scroller.scrollTop,327,'restore the real .overview-content scroll container');assert.equal(overview.scrollTop,77);assert.equal(list.scrollTop,91);
   if(feed)assert.equal(overview.querySelector(`[data-session="${ids.a}"] .feed`).scrollTop,43);
   assert.equal(w.history.length,initialLength+1,'popstate does not create a new route');
   await move(w,'forward');assert(overview.hidden);assert.equal(w.T.getSelected(),ids.a);
   const chatKey=w.history.state.cockdexNav.key;
   const forwarded=w.renderUnit({kind:'collaborator',text:'Incoming coordination',source_thread_id:ids.b,source_title:'Source chat',message_id:'source-link',sequence:7,history_version:'v1'},ids.a,'detail');d.body.append(forwarded);forwarded.querySelector('.chat-collaborator-link').click();await navigationIdle(w);
   assert.equal(w.T.getSelected(),ids.b,'incoming source link opens the exact transport chat even outside current filters');await move(w,'back');assert.equal(w.T.getSelected(),ids.a);assert.equal(w.history.state.cockdexNav.key,chatKey,'source-chat navigation preserves Back to the receiving conversation');forwarded.remove();
   d.getElementById('shell-settings').click();assert(d.getElementById('shell-settings-dialog').open);
   await move(w,'back');assert(!d.getElementById('shell-settings-dialog').open);assert.equal(w.history.state.cockdexNav.key,chatKey);assert(overview.hidden);
   await move(w,'forward');assert(d.getElementById('shell-settings-dialog').open,'forward reopens exactly its own settings layer');
   assert(w.CockdexNavigation.back());assert(w.CockdexNavigation.back(),'rapid Back is absorbed until popstate');await navigationIdle(w);
   assert.equal(w.history.state.cockdexNav.key,chatKey);assert(!d.getElementById('shell-settings-dialog').open);
   d.getElementById('shell-chat-info').click();assert(d.getElementById('shell-agents-dialog').open);
   assert(w.CockdexNavigation.back());await navigationIdle(w);assert(!d.getElementById('shell-agents-dialog').open);assert.equal(w.T.getSelected(),ids.a);
   d.getElementById('sidebar-open').click();assert(d.querySelector('.app-shell').classList.contains('sidebar-open'));
   await move(w,'back');assert(!d.querySelector('.app-shell').classList.contains('sidebar-open'));assert.equal(w.history.state.cockdexNav.key,chatKey);
   w.HTMLDialogElement.prototype.showModal=function(){this.open=true;};w.HTMLDialogElement.prototype.close=function(){this.open=false;this.dispatchEvent(new w.Event('close'));};
   w.eval('openChatImage("/api/control/chat-image?id='+ids.a+'&entry=1&image=0","QA image")');
   assert(w.CockdexNavigation.back());assert(w.CockdexNavigation.back());await navigationIdle(w);
   assert(!d.querySelector('.chat-image-viewer').open);assert.equal(w.history.state.cockdexNav.key,chatKey);
   assert(w.CockdexNavigation.back());await navigationIdle(w);assert(!overview.hidden);
   const filters=overview.querySelector('.view-options-filter'),filterPanel=d.getElementById(filters.getAttribute('aria-controls'));filters.click();assert(filterPanel.open);
   await move(w,'back');assert(!filterPanel.open);assert.equal(filters.getAttribute('aria-expanded'),'false');assert(!overview.hidden);
   assert.equal(w.CockdexNavigation.back(),false,'the Cockdex root never traverses into another origin or exits through WebView history');
  }finally{dom.window.close();}
 }
 const {dom,w}=setup(false,'http://127.0.0.1:8765/#control='+ids.a);
 try{
  w.chatShell.update(structuredClone(base));assert.equal(w.T.getSelected(),ids.a);
  assert(w.CockdexNavigation.back());await navigationIdle(w);
  assert(!w.document.getElementById('overview-workspace').hidden,'notification deep link has an owned all-sessions parent');
  assert.equal(w.CockdexNavigation.back(),false);
  w.chatShell.choose(ids.a);const firstKey=w.history.state.cockdexNav.key;
  const hashChanged=new Promise(resolve=>w.addEventListener('hashchange',resolve,{once:true}));w.location.hash='control='+ids.b;await hashChanged;await navigationIdle(w);
  assert.equal(w.T.getSelected(),ids.b,'external notification hash opens its exact chat');
  await move(w,'back');assert.equal(w.T.getSelected(),ids.a);assert.equal(w.history.state.cockdexNav.key,firstKey,'one Back returns to prior route without a duplicated notification hash entry');
  for(const request of ['same-question','new-question','new-question']){
   const changed=new Promise(resolve=>w.addEventListener('hashchange',resolve,{once:true}));
   w.location.hash='control='+ids.a+'&request='+request;await changed;await navigationIdle(w);
   assert.equal(w.history.state?.cockdexNav?.key,firstKey,'same-chat notification hash is coalesced into its existing owned route');
  }
  await move(w,'back');assert(!w.document.getElementById('overview-workspace').hidden,'one browser Back after repeated same-chat notifications returns to overview');
 }finally{dom.window.close();}
}
async function preservedStateRoutes(){
 const {dom,w}=setup();
 try{
  w.chatShell.update(structuredClone(base));w.chatShell.choose(ids.a);
  const owned=w.history.state;
  // replaceState does not emit hashchange. Model the explicit callback that a
  // same-document router/native notification invokes after preserving state.
  w.history.replaceState(owned,'','#s='+ids.b);
  w.dispatchEvent(new w.HashChangeEvent('hashchange'));await navigationIdle(w);
  assert.equal(w.T.getSelected(),ids.b,'a retained key does not own another chat URL');
  assert.equal(w.history.state.cockdexNav.route.selection,ids.b);
  const popped=new Promise(resolve=>w.addEventListener('popstate',resolve,{once:true}));w.history.back();await popped;await navigationIdle(w);
  assert.equal(w.T.getSelected(),ids.a,'Back after a preserved-state URL change restores the previous chat');
  assert.equal(w.location.hash,'#s='+ids.a,'Back URL agrees with the restored snapshot');
  w.chatShell.choose(ids.b);
  const current=w.history.state,stableLength=w.history.length;
  w.history.replaceState(current,'','#s='+encodeURIComponent(ids.b).replace(/-/g,'%2D'));
  w.dispatchEvent(new w.HashChangeEvent('hashchange'));await navigationIdle(w);
  assert.equal(w.history.state.cockdexNav.key,current.cockdexNav.key,'equivalent decoded chat URL keeps its owned state');
  assert.equal(w.history.length,stableLength,'normalized route equivalence adds no entry');
  w.history.replaceState(w.history.state,'','#page=accounts');
  w.dispatchEvent(new w.HashChangeEvent('hashchange'));await navigationIdle(w);
  assert.equal(w.history.state.cockdexNav.route.page,'accounts','retained task state does not own another page URL');
  w.history.replaceState(w.history.state,'','#settings=pair&pair_request=exact%2Frequest');
  w.dispatchEvent(new w.HashChangeEvent('hashchange'));await navigationIdle(w);
  assert.equal(w.location.hash,'','a settings action is never swallowed by the route ownership shortcut');
 }finally{dom.window.close();}
}
async function mobileOverviewSplitRegression(){
 const {dom,w,mobile}=setup(true,'http://127.0.0.1:8765/','',{'monitor-overview-view':'split'});
 try{
  const d=w.document;w.fetch=()=>new Promise(()=>{});
  w.eval(fs.readFileSync(root+'chat-filters.js','utf8'));w.chatShell.update(structuredClone(base));
  const overview=d.getElementById('overview-workspace'),workspace=d.getElementById('workspace'),content=overview.querySelector('.overview-content');
  const view=d.getElementById('view'),sort=d.getElementById('sort'),density=d.getElementById('density'),options=overview.querySelector('.view-options-filter'),panel=d.getElementById(options.getAttribute('aria-controls'));
  assert.equal(view.value,'rows','phone controls describe the effective list mode');assert.equal(w.T.settings.view,'split','the raw desktop preference remains unchanged');assert(view.querySelector('option[value="split"]').hidden,'phone menu does not offer an unavailable split layout');
  assert.equal(w.localStorage.getItem('monitor-overview-view'),'split');assert.equal(w.chatShell.overviewIsSplit(),false);
  assert(!content.classList.contains('split'));assert(workspace.hidden);assert(!overview.contains(workspace),'mobile overview has no empty detail/welcome panel');
  assert.equal(overview.querySelector('#shell-welcome-new'),null,'mobile overview has no redundant new-chat CTA');
  assert(panel.contains(sort)&&panel.contains(density),'mobile sorting and density live in the shared options sheet');
  assert(!overview.querySelector('.view-options').contains(sort));
  options.click();const optionsPopped=new Promise(resolve=>w.addEventListener('popstate',resolve,{once:true}));panel.querySelector('.view-options-close').click();await optionsPopped;await navigationIdle(w);
  assert.equal(view.value,'rows','unchanged-layer restore keeps the effective phone mode rather than selecting a hidden split option');assert.equal(w.T.settings.view,'split');assert(view.querySelector('option[value="split"]').hidden);
  Object.assign(w.T.settings,{search:'Build',sort:'title'});d.getElementById('search').value='Build';sort.value='title';sort.dispatchEvent(new w.Event('change',{bubbles:true}));
  const project=d.getElementById('chat-filter-project');project.value='value:d:/project';project.dispatchEvent(new w.Event('change',{bubbles:true}));content.scrollTop=327;
  const row=overview.querySelector('[data-session="'+ids.a+'"]');assert(row);row.click();
  assert(overview.hidden,'mobile overview row opens the dedicated conversation page');assert.equal(w.T.getSelected(),ids.a);assert.equal(w.location.hash,'#s='+ids.a);
  const popped=new Promise(resolve=>w.addEventListener('popstate',resolve,{once:true}));w.history.back();await popped;await navigationIdle(w);
  assert(!overview.hidden);assert(workspace.hidden);assert.equal(content.scrollTop,327);assert.equal(w.T.settings.search,'Build');assert.equal(sort.value,'title');assert.equal(project.value,'value:d:/project');
  assert.equal(w.localStorage.getItem('monitor-overview-view'),'split','mobile navigation never overwrites the desktop preference');
  mobile(false);assert.equal(w.chatShell.overviewIsSplit(),true);assert.equal(view.value,'split');assert(!view.querySelector('option[value="split"]').hidden);assert(content.classList.contains('split'));assert(content.contains(workspace));assert(!workspace.hidden);
  assert.equal(sort.closest('.view-options'),overview.querySelector('.view-options'));assert.equal(density.closest('.view-options'),overview.querySelector('.view-options'));
  const order=[...overview.querySelector('.view-options').children].filter(element=>element.tagName==='LABEL').map(label=>label.querySelector('select')?.id);
  assert.deepEqual(order,['view','sort','density'],'desktop toolbar restores view/sort/density ordering');
  const selected=overview.querySelector('[data-session="'+ids.a+'"]');selected.click();assert(!overview.hidden,'desktop split keeps row selection in the overview');
  mobile(true);assert.equal(w.chatShell.overviewIsSplit(),false);assert(workspace.hidden);assert(!overview.contains(workspace));assert(panel.contains(sort)&&panel.contains(density));
  assert.equal(w.localStorage.getItem('monitor-overview-view'),'split');
 }finally{dom.window.close();}
}
async function unchangedOverlayRestoreRegression(){
 const move=async(w,direction)=>{const popped=new Promise(resolve=>w.addEventListener('popstate',resolve,{once:true}));w.history[direction]();await popped;await navigationIdle(w);};
 for(const mobile of [false,true]){
  const {dom,w,draft,deliver}=setup(mobile);
  try{
   const d=w.document;
   w.fetch=async()=>({ok:true,json:async()=>({})});
   w.monitorControl.notificationSettings=async()=>({questions:true,completions:true});
   w.monitorControl.desktopSettings=async()=>({supported:false});w.monitorControl.petSettings=async()=>({available:false,characters:[]});
   w.eval(fs.readFileSync(root+'chat-filters.js','utf8'));w.chatShell.update(structuredClone(base));
   w.OverlayFixtureData=structuredClone(base);w.eval('lastData=window.OverlayFixtureData;');
   deliver({threads:[{id:ids.a,title:'Build controlled draft',cwd:'D:/Project',status:'idle',messages:[]}],pending:[]});
   w.chatShell.choose(ids.a);await navigationIdle(w);
   const timeline=d.createElement('div');timeline.className='control-timeline';draft.before(timeline);
   timeline.scrollTop=149;d.getElementById('workspace').scrollTop=29;draft.value='Keep unsent draft';draft.focus();draft.setSelectionRange(5,11);
   w.eval(`(()=>{window.OverlayRenderQA={apply:0,render:0};const apply=applyPage,render=renderPage;applyPage=function(...args){window.OverlayRenderQA.apply++;return apply(...args);};renderPage=function(...args){window.OverlayRenderQA.render++;return render(...args);};})()`);
   const trigger=d.getElementById('shell-settings'),modal=d.getElementById('shell-settings-dialog'),list=d.getElementById('collection'),rows=[...list.children];
   trigger.click();assert(modal.open);await new Promise(resolve=>setTimeout(resolve,0));
   d.querySelector('[aria-label="Đóng cài đặt"]').click();await navigationIdle(w);
   assert.equal(w.OverlayRenderQA.apply,0,'unchanged Settings close avoids applying the underlying page');
   assert.equal(w.OverlayRenderQA.render,0,'unchanged Settings close avoids full page render');
   assert.deepEqual([...list.children],rows);assert.equal(draft.value,'Keep unsent draft');assert.equal(d.activeElement,draft);
   assert.equal(draft.selectionStart,5);assert.equal(draft.selectionEnd,11);assert.equal(timeline.scrollTop,149);assert.equal(d.getElementById('workspace').scrollTop,29);
   // Browser Back closes the same overlay without reapplying its route, too.
   trigger.focus();trigger.click();await move(w,'back');assert(!modal.open);assert.equal(w.OverlayRenderQA.apply,0);assert.equal(w.OverlayRenderQA.render,0);
   await move(w,'forward');assert(modal.open,'Forward retains normal overlay restoration');
   assert(w.OverlayRenderQA.apply>0,'Forward is not mistaken for closing an unchanged layer');
   d.querySelector('[aria-label="Đóng cài đặt"]').click();await navigationIdle(w);
   // A true route change must still restore the page, settings, identity filter,
   // and actual scroll container rather than taking the same-route shortcut.
   d.getElementById('page-overview').click();w.chatShell.update(structuredClone(base));
   Object.assign(w.T.settings,{view:'rows',source:'all',search:'Build',sort:'title'});
   for(const name of ['view','source','search','sort'])d.getElementById(name).value=w.T.settings[name];
   d.getElementById('view').dispatchEvent(new w.Event('change',{bubbles:true}));
   const project=d.getElementById('chat-filter-project');project.value='value:d:/project';project.dispatchEvent(new w.Event('change',{bubbles:true}));
   const scroller=d.querySelector('#overview-workspace .overview-content');scroller.scrollTop=327;
   const card=d.querySelector('#overview-collection [data-session="'+ids.a+'"]');assert(card);card.click();
   const applyBefore=w.OverlayRenderQA.apply;await move(w,'back');
   assert(w.OverlayRenderQA.apply>applyBefore,'actual chat→overview Back reapplies the restored page');
   assert(w.OverlayRenderQA.render>0,'actual navigation still renders the cached page data');
   assert(!d.getElementById('overview-workspace').hidden);assert.equal(w.T.settings.search,'Build');assert.equal(w.T.settings.sort,'title');assert.equal(project.value,'value:d:/project');assert.equal(scroller.scrollTop,327);
   const options=d.querySelector('#overview-workspace .view-options-filter');options.focus();options.click();
   const beforeOptions={...w.OverlayRenderQA},overviewRows=[...d.querySelectorAll('#overview-collection [data-session]')];
   const optionPanel=d.getElementById(options.getAttribute('aria-controls'));optionPanel.querySelector('.view-options-close').click();await navigationIdle(w);
   assert.equal(w.OverlayRenderQA.apply,beforeOptions.apply);assert.equal(w.OverlayRenderQA.render,beforeOptions.render);
   assert.deepEqual([...d.querySelectorAll('#overview-collection [data-session]')],overviewRows);assert.equal(d.activeElement,options);assert.equal(scroller.scrollTop,327);assert.equal(project.value,'value:d:/project');
  }finally{dom.window.close();}
 }
 // A same-route history snapshot with different presentation state is genuine
 // restoration work, even if the current entry happens to be an overlay.
 const {dom,w}=setup();
 try{
  w.fetch=async()=>({ok:true,json:async()=>({})});w.chatShell.update(structuredClone(base));
  w.document.getElementById('shell-settings').click();
  const overlay=w.history.state.cockdexNav,changed=structuredClone(overlay);changed.key='different-presentation';delete changed.overlay;delete changed.target;changed.snapshot.settings.search='Review';
  w.eval(`(()=>{window.OverlayApplyCount=0;const apply=applyPage;applyPage=function(...args){window.OverlayApplyCount++;return apply(...args);};})()`);
  w.dispatchEvent(new w.PopStateEvent('popstate',{state:{cockdexNav:changed}}));
  assert.equal(w.T.settings.search,'Review');assert.equal(w.OverlayApplyCount,1,'changed same-route presentation retains full restoration');
 }finally{dom.window.close();}
}
async function fullControllerIntegration(){
 const dom=new JSDOM(html,{url:'http://127.0.0.1:8765/#control='+ids.c,runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window;
 const style=w.document.createElement('style');style.textContent=css;w.document.head.append(style);
 const shellMedia=new w.EventTarget();shellMedia.matches=false;
 w.scrollTo=()=>{};w.matchMedia=query=>query==='(max-width:760px)'?shellMedia:{matches:false,addEventListener(){}};w.HTMLElement.prototype.scrollIntoView=()=>{};
 const preferenceRequests=[];let preferenceState={questions:false,completions:false};
 let calls=0,current={version:1,connected:true,threads:[{id:ids.c,title:'Interactive chat',cwd:'D:/Interactive',status:'running',messages:[{id:'message',role:'assistant',text:'Hello **Codex**'}]}],pending:[{key:'question',thread_id:ids.c,state:'pending',method:'item/tool/requestUserInput',params:{questions:[{id:'q1',question:'Choose a direction?',options:[{label:'A'},{label:'B'}]}]}}]};
 w.fetch=async(url,options={})=>{
  calls++;
  if(url.endsWith('/status'))return{ok:true,json:async()=>({local:true,authenticated:true,csrf:'csrf'})};
  if(url.endsWith('/notification-preferences')){preferenceRequests.push(options);if(options.body)preferenceState={...preferenceState,...JSON.parse(options.body)};return{ok:true,json:async()=>structuredClone(preferenceState)};}
  if(options.body)return{ok:true,json:async()=>({accepted:true})};
  const query=new URL(url,w.location.href).searchParams;
  return{ok:true,json:async()=>query.get('version')===String(current.version)?{version:current.version,unchanged:true}:structuredClone(current)};
 };
 w.eval(`startMonitor=function(){applyView();readHash();};refresh=async()=>{};window.T={settings,views,getSelected:()=>selected,setPage};`);
 w.eval(fs.readFileSync(root+'control.js','utf8'));
 w.eval(fs.readFileSync(root+'view-options.js','utf8'));w.eval(shell);
 const tick=()=>new Promise(resolve=>setTimeout(resolve,30));
 try{
  await tick();await tick();
  const d=w.document,host=d.getElementById('controlled-detail');
  assert.equal(w.T.getSelected(),ids.c,'notification deep link selects exact controller chat');
  assert.equal(host.hidden,false,'owned thread switches from read-only host to embedded controller');
  assert(host.querySelector('.control-main'));assert(!d.getElementById('readonly-detail').querySelector('.control-main'));
  assert.equal(d.querySelectorAll('.control-main').length,1,'one controller DOM across modal/inline transitions');
  const form=host.querySelector('.control-request'),free=form.querySelector('textarea');
  assert(form&&free);assert.equal(host.querySelector('.control-message.assistant').textContent,'Hello **Codex**','running text remains a stable streaming node');
  const composer=host.querySelector('.control-composer'),context=composer.querySelector('.shell-composer-context');
  assert.equal(context,null,'composer must not duplicate folder and model metadata');
  assert.equal(d.getElementById('shell-chat-model').textContent,'');
  assert.equal(d.querySelector('.sidebar-brand #shell-settings').nextElementSibling.id,'sidebar-close');
  const ownedChatKey=w.history.state.cockdexNav.key,requestFocus=[];
  w.HTMLElement.prototype.scrollIntoView=function(){if(this.dataset.request)requestFocus.push(this.dataset.request);};
  const notification=new Promise(resolve=>w.addEventListener('hashchange',resolve,{once:true}));
  w.location.hash='control='+ids.c+'&request=question';await notification;await navigationIdle(w);
  assert.equal(w.history.state.cockdexNav.key,ownedChatKey,'same-chat notification coalesces when the real controller handles the hash first');
  current.version++;d.dispatchEvent(new w.Event('visibilitychange'));await tick();
  assert(requestFocus.includes('question'),'same-chat hash coalescing preserves the exact controller request target');
  const retainedState=w.history.state;
  w.history.replaceState(retainedState,'','#control='+ids.c+'&request=question');
  w.dispatchEvent(new w.HashChangeEvent('hashchange'));await navigationIdle(w);
  current.version++;d.dispatchEvent(new w.Event('visibilitychange'));await tick();
  assert.equal(requestFocus.filter(key=>key==='question').length,2,'a preserved state key still lets the controller process the exact same-chat request');
  free.value='Keep typed answer';free.focus();
  const observer=new w.MutationObserver(()=>{});observer.observe(form,{attributes:true,characterData:true,childList:true,subtree:true});
  d.dispatchEvent(new w.Event('visibilitychange'));await tick();
  assert.equal(observer.takeRecords().length,0,'unchanged controller response preserves inline request exactly');
  assert.equal(composer.querySelector('.shell-composer-context'),context,'context row is attached once');
  current.version=2;current.threads[0].messages[0].text+=' streaming';
  d.dispatchEvent(new w.Event('visibilitychange'));await tick();
  assert.equal(d.activeElement,free);assert.equal(free.value,'Keep typed answer');assert.equal(host.querySelector('.control-request'),form);
  current.version=3;current.threads[0].status='idle';d.dispatchEvent(new w.Event('visibilitychange'));await tick();
  assert.equal(host.querySelector('.control-message.assistant strong').textContent,'Codex','completed message reuses Markdown renderer');
  current.version=4;current.threads[0].messages[0].text='Hello **Codex**\n\nSecond paragraph\n\n- First item\n- Second item\n\n```\nfirst line\nsecond line\n```';
  d.dispatchEvent(new w.Event('visibilitychange'));await tick();
  const completed=host.querySelector('.control-message.assistant'),markdown=completed.querySelector('.chat-markdown');
  assert.equal(w.getComputedStyle(completed).whiteSpace,'normal','completed Markdown does not inherit raw-stream whitespace');
  assert.equal(w.getComputedStyle(markdown).whiteSpace,'normal');
  for(const blank of markdown.querySelectorAll('p:has(>br:only-child)'))assert.equal(w.getComputedStyle(blank).display,'none','blank source line is not another full line-height block');
  assert.equal(w.getComputedStyle(markdown.querySelector('pre')).whiteSpace,'pre-wrap','code preserves line breaks');
  observer.disconnect();
  w.monitorControl.pairPhone();await tick();
  assert.equal(d.querySelector('.control-overlay').hidden,false,'phone pairing remains a modal action');
  const close=[...d.querySelectorAll('.control-bar button')].find(button=>button.textContent==='Đóng');close.click();await tick();
  assert.equal(host.querySelector('.control-main')!==null,true,'closing pairing returns same controller to selected chat');
  assert.equal(host.querySelector('.control-request'),form,'modal did not rebuild pending question');
  await navigationIdle(w);
  w.monitorControl.pairPhone();await tick();assert(w.CockdexNavigation.back());await navigationIdle(w);
  assert(d.querySelector('.control-overlay').hidden,'native Back closes pairing via the typed modal API');
  assert.equal(host.querySelector('.control-request'),form);
  const traverse=async direction=>{const done=new Promise(resolve=>w.addEventListener('popstate',resolve,{once:true}));w.history[direction]();await done;await navigationIdle(w);};
  d.getElementById('shell-settings').click();assert(d.getElementById('shell-settings-dialog').open);
  const exactPairRequest='a'.repeat(64);w.monitorControl.pairPhone(exactPairRequest);await tick();assert.equal(w.history.state.cockdexNav.overlay,'pair');
  assert.equal(w.history.state.cockdexNav.target,exactPairRequest);assert(!d.getElementById('shell-settings-dialog').open,'a new pairing modal closes the blocking native settings top layer');
  await traverse('back');assert(d.querySelector('.control-overlay').hidden,'browser Back closes pairing only');assert.equal(w.T.getSelected(),ids.c);
  await traverse('forward');assert(!d.querySelector('.control-overlay').hidden,'browser Forward restores pairing without adding history');
  assert.equal(w.history.state.cockdexNav.target,exactPairRequest,'pairing Forward preserves the exact original pending request');
  assert([...d.querySelectorAll('.control-pair button')].some(button=>button.textContent==='Xem tất cả yêu cầu'&&!button.hidden),'forward restored the targeted pairing view');
  assert(w.CockdexNavigation.back());await navigationIdle(w);
  w.monitorControl.newChat();await tick();assert.equal(w.history.state.cockdexNav.overlay,'create');assert(w.CockdexNavigation.back());assert(w.CockdexNavigation.back());await navigationIdle(w);
  assert(d.querySelector('.control-overlay').hidden,'native Back closes new-chat modal only');assert.equal(w.T.getSelected(),ids.c);
  assert(calls<60,'no recursive poll/mount request loop after modal transitions');
  preferenceRequests.length=0;
  assert.deepEqual(JSON.parse(JSON.stringify(await w.monitorControl.notificationSettings())),{questions:false,completions:false});
  assert.deepEqual(JSON.parse(JSON.stringify(await w.monitorControl.notificationSettings({questions:true}))),{questions:true,completions:false});
  assert.equal(preferenceRequests[0].method,'GET');assert.equal(preferenceRequests[1].method,'POST');
  assert.equal(preferenceRequests[1].headers['X-Monitor-CSRF'],'csrf');
  assert.equal(preferenceRequests[1].credentials,'same-origin');assert.equal(preferenceRequests[1].cache,'no-store');
  assert.equal(JSON.parse(preferenceRequests[1].body).questions,true);assert(!Object.hasOwn(JSON.parse(preferenceRequests[1].body),'completions'));
  assert(w.CockdexNavigation.back());await navigationIdle(w);assert(!d.getElementById('overview-workspace').hidden);
  const rootKey=w.history.state.cockdexNav.key;shellMedia.matches=true;shellMedia.dispatchEvent(new w.Event('change'));
  d.getElementById('sidebar-open').click();assert(d.querySelector('.app-shell').classList.contains('sidebar-open'));
  w.monitorControl.pairPhone();await tick();assert(!d.querySelector('.app-shell').classList.contains('sidebar-open'),'pairing replaces and closes the drawer layer');
  assert(w.CockdexNavigation.back());await navigationIdle(w);assert.equal(w.history.state.cockdexNav.key,rootKey);assert(!d.getElementById('overview-workspace').hidden);
  assert.equal(w.CockdexNavigation.back(),false,'pairing from drawer returns directly to its original overview');
  await tick();
 }finally{dom.window.close();}
}
async function keyboardAnswerRegression(){
 const {dom,w,viewport}=setup(true);
 try{
  const d=w.document,form=d.createElement('div'),answer=d.createElement('textarea'),other=d.createElement('input');
  form.className='control-request';form.append(answer);d.body.append(form,other);
  let scrolls=0;answer.scrollIntoView=options=>{scrolls++;assert.equal(options.block,'center');};
  answer.value='Preserve answer';answer.focus();viewport.height=450;viewport.dispatchEvent(new w.Event('resize'));
  await new Promise(resolve=>w.requestAnimationFrame(resolve));
  assert.equal(scrolls,1,'focused response is brought above mobile keyboard');
  assert.equal(d.activeElement,answer);assert.equal(answer.value,'Preserve answer');
  viewport.dispatchEvent(new w.Event('resize'));other.focus();
  await new Promise(resolve=>w.requestAnimationFrame(resolve));
  assert.equal(scrolls,1,'deferred scroll cannot pull focus back after user changes fields');
 }finally{dom.window.close();}
}
async function dialogBackdropRegression(){
 const {dom,w}=setup();
 try{
  const d=w.document;
  w.chatShell.update(structuredClone(base));w.chatShell.choose(ids.a);await navigationIdle(w);
  for(const [triggerId,dialogId,closeLabel]of [['shell-settings','shell-settings-dialog','Đóng cài đặt'],['shell-chat-info','shell-agents-dialog','Đóng trạng thái hội thoại']]){
   const trigger=d.getElementById(triggerId),dialog=d.getElementById(dialogId);
   dialog.getBoundingClientRect=()=>({left:100,top:100,right:500,bottom:700});
   const pointer=(type,x,y)=>dialog.dispatchEvent(new w.MouseEvent(type,{clientX:x,clientY:y,button:0,bubbles:true}));const click=(x,y)=>{pointer('pointerdown',x,y);pointer('click',x,y);};
   trigger.focus();trigger.click();assert(dialog.open);
   const key=w.history.state.cockdexNav.key;
   click(110,110);assert(dialog.open,'inside dialog padding is not the backdrop');
   assert.equal(w.history.state.cockdexNav.key,key,'inside padding does not navigate Back');
   click(490,690);assert(dialog.open,'lower/right padding also stays open');
   dialog.querySelector('h2').dispatchEvent(new w.MouseEvent('click',{clientX:150,clientY:140,bubbles:true}));
   assert(dialog.open,'clicking dialog content stays open');
   pointer('pointerdown',150,150);pointer('click',90,110);assert(dialog.open,'drag from content to backdrop stays open');pointer('click',90,110);assert(dialog.open,'unpaired synthetic/keyboard click cannot dismiss');click(90,110);assert(!dialog.open,'outside left border closes only this dialog');await navigationIdle(w);
   assert.equal(d.activeElement,trigger,'backdrop dismissal restores trigger focus');
   trigger.click();assert(dialog.open);const cancel=new w.Event('cancel',{cancelable:true});dialog.dispatchEvent(cancel);
   assert(cancel.defaultPrevented);assert(!dialog.open,'native Escape/cancel still closes');await navigationIdle(w);
   trigger.click();assert(dialog.open);dialog.querySelector('[aria-label="'+closeLabel+'"]').click();
   assert(!dialog.open,'explicit Close still works');await navigationIdle(w);
  }
 }finally{dom.window.close();}
}
async function viewportLayoutRegression(){
 const {dom,w,viewport,orientation}=setup(true,undefined,undefined,undefined,'portrait-primary');
 try{
  const d=w.document,input=d.createElement('textarea');d.body.append(input);
  const resize=(width,layoutHeight,visualHeight)=>{w.innerWidth=width;w.innerHeight=layoutHeight;viewport.height=visualHeight;viewport.dispatchEvent(new w.Event('resize'));};
  const settle=()=>new Promise(resolve=>w.requestAnimationFrame(()=>w.requestAnimationFrame(resolve)));
  const keyboard=()=>d.documentElement.classList.contains('keyboard-open');
  resize(390,840,840);await settle();input.focus();assert(!keyboard(),'focused input without IME keeps ordinary layout');
  resize(390,840,450);assert(keyboard(),'same-width visual viewport shrink detects IME');
  resize(390,840,840);assert(!keyboard(),'IME close clears state while focus stays');
  resize(390,450,450);assert(keyboard(),'adjustResize shrinking both heights retains the same-width baseline');
  resize(390,840,840);assert(!keyboard());
  // Visual viewport can report the new orientation before innerHeight.
  orientation.type='landscape-primary';resize(700,840,840);assert(!keyboard(),'width/orientation-only signal cannot classify the old heights as IME');
  resize(700,840,420);assert(!keyboard(),'rotation cannot retain the old taller layout height');
  input.blur();input.focus();assert(!keyboard(),'intermediate focus events cannot regrow a stale portrait baseline');
  resize(700,420,420);await settle();assert(!keyboard(),'settled focused landscape is not an IME');
  resize(700,420,220);assert(keyboard(),'IME still opens after rotation');
  resize(700,420,420);assert(!keyboard(),'landscape IME close recovers');
  // The inverse event order must also be harmless when returning to portrait.
  orientation.type='portrait-primary';resize(390,840,420);assert(!keyboard());
  resize(390,840,840);await settle();assert(!keyboard());
  resize(390,450,450);assert(keyboard(),'portrait baseline grows after the delayed visual resize');
  resize(390,840,840);assert(!keyboard());
  // Orientation-only transitions are observed even if width is unchanged.
  orientation.type='landscape-primary';orientation.dispatchEvent(new w.Event('change'));
  w.innerHeight=420;viewport.height=420;viewport.dispatchEvent(new w.Event('resize'));await settle();
  assert(!keyboard(),'orientation event resets a focused same-width layout');
  resize(390,420,220);assert(keyboard());resize(390,420,420);assert(!keyboard());
  // A superseded callback must not clear the newer layout's pending interval.
  const raf=w.requestAnimationFrame,pending=[];w.requestAnimationFrame=callback=>pending.push(callback);
  orientation.type='portrait-primary';resize(390,840,840);pending.shift()();
  orientation.type='landscape-primary';resize(700,420,420);
  pending.shift()(); // Retired portrait reconciliation.
  resize(700,420,220);assert(!keyboard(),'stale generation cannot activate keyboard logic during a newer transition');
  resize(700,420,420);pending.shift()();pending.shift()();
  resize(700,420,220);assert(keyboard(),'same-width IME detection resumes after the current generation settles');
  resize(700,420,420);assert(!keyboard());w.requestAnimationFrame=raf;
  assert.equal(d.activeElement,input);
 }finally{dom.window.close();}
}
async function mediumCardHistory(){
 const {dom,w}=setup();
 try{
  const data=structuredClone(base),session=data.sessions[0],requests=[];
  session.local=true;
  session.entries_seen=6;
  session.conversation_preview.forEach((entry,i)=>entry.sequence=5+i);
  session.timeline=[];
  const item=(sequence,text)=>({sequence,kind:'assistant',text,timestamp:now+sequence});
  const pages={
   tail:{before:4,end:6,entries:[item(5,'Message five'),item(6,'Message six')]},
   4:{before:2,end:4,entries:[item(3,'Message three'),item(4,'Message four')]},
   2:{before:0,end:2,entries:[item(1,'Message one'),item(2,'Message two')]},
  };
  w.fetch=async url=>{
   const request=new w.URL(url,w.location.origin);
   assert.equal(request.pathname,'/api/history');
   const cursor=request.searchParams.get('before')||'tail';
   requests.push(cursor);
   return {ok:true,json:async()=>({...pages[cursor],history_version:['fixture'],entries_seen:6})};
  };
  const tick=()=>new Promise(resolve=>w.setTimeout(resolve,0));
  w.T.setPage('overview');
  w.chatShell.update(data);
  const card=w.document.querySelector(`#overview-collection [data-session="${ids.a}"]`);
  const feed=card.querySelector('.feed');
  assert(card.classList.contains('medium'));
  assert.deepEqual(requests,[],'cards do not fetch history in the background before interaction');
  feed.dispatchEvent(new w.Event('pointerenter'));
  await tick();
  assert.deepEqual(requests,['tail'],'hover buffers the newest page once');
  feed.scrollTop=220;
  const wheel=()=>feed.dispatchEvent(new w.WheelEvent('wheel',{deltaY:-50,bubbles:true}));
  wheel();
  await tick();
  assert(feed.textContent.includes('Message six'));
  assert.equal(card.querySelector('.feed'),feed);
  assert.deepEqual(requests,['tail','4'],'first upward gesture consumes the buffered tail and buffers older history');
  feed.scrollTop=250;
  wheel();
  await tick();
  assert(feed.textContent.includes('Message three'),'an older page is visible before scrolling to zero');
  assert.equal(card.querySelector('.feed'),feed,'prepending history keeps the wheel target');
  assert.deepEqual(requests,['tail','4','2'],'each cursor is requested only once');
  feed.scrollTop=120;
  const touch=(name,clientY)=>{
   const event=new w.Event(name);
   Object.defineProperty(event,'touches',{value:[{clientY}]});
   feed.dispatchEvent(event);
  };
  touch('touchstart',10);
  touch('touchmove',50);
  await tick();
  assert(feed.textContent.includes('Message one'),'a touch drag also loads older history');
  wheel();
  await tick();
  assert.deepEqual(requests,['tail','4','2'],'reaching the beginning stops pagination');
 }finally{dom.window.close();}
}

async function chatNavigationRegression(){
 const {dom,w}=setup(true,undefined,undefined,undefined,undefined,true),d=w.document,tick=()=>new Promise(resolve=>setTimeout(resolve,25));
try{
 const incoming={kind:'collaborator',text:'Long body '.repeat(80),source_thread_id:ids.b,source_title:'Readable chat',message_id:'incoming',sequence:1,history_version:'v1'};
 const agent={...incoming,message_id:'agent',message_source:'native_agent',agent_uuid_provenance:'native_ancestry',source_display_name:'Readable agent',source_display_name_provenance:'native_ancestry_name'};
 const outgoing={...incoming,message_id:'outgoing',direction:'outgoing',target_thread_id:ids.b,target_title:'Readable chat',delivery_state:'accepted'};
 for(const unit of[incoming,agent,outgoing]){const article=w.T.renderUnit(unit,ids.a,'detail');d.body.append(article);const header=article.querySelector('.chat-collaborator-source'),identity=header.querySelector('.chat-collaborator-identity'),toggle=header.querySelector('button');assert(identity);assert(identity.querySelector('a'));assert(!identity.querySelector('a').textContent.includes('Chat ·'));assert(!identity.querySelector('a').textContent.includes('Agent ·'));assert(toggle.querySelector('svg'));assert.equal(toggle.getAttribute('aria-expanded'),'false');toggle.click();assert.equal(toggle.getAttribute('aria-expanded'),'true');assert.equal(toggle.querySelector('path').getAttribute('d'),'m6 15 6-6 6 6');}
 assert.equal(d.getElementById('shell-chat-info').textContent,'');assert.equal(d.getElementById('shell-chat-info').querySelectorAll('circle').length,3);assert.equal(d.querySelector('.chat-search-toggle').textContent,'');assert(d.querySelector('.chat-search-toggle circle'));assert.equal(d.querySelector('.chat-search-toggle').getAttribute('aria-label'),'Tìm trong chat');
 w.T.setPage('tasks');w.chatShell.update(structuredClone(base));w.chatShell.select(ids.a);const view=w.T.views.panel;view.id=ids.a;
 const data={session:{id:ids.a,title:'Readonly',status:'done',accounts:[],requests:0},timeline:[{kind:'assistant',sequence:1,text:'First'}],history_entries:[{kind:'assistant',sequence:1,text:'First'}],history_before:0,history_version:'v1',entries_seen:1,requests:[],offset:0,limit:20,request_total:0};w.T.renderDetail(data,view);
 let scroll=d.querySelector('#detail .detail-scroll'),height=2000;Object.defineProperties(scroll,{clientHeight:{configurable:true,get:()=>400},scrollHeight:{configurable:true,get:()=>height}});scroll.scrollTop=200;scroll._readingHistory=true;scroll.getBoundingClientRect=()=>({bottom:600});d.querySelector('.app-content').getBoundingClientRect=()=>({top:0});scroll.dispatchEvent(new w.Event('scroll'));await tick();const jump=d.querySelector('.shell-jump-bottom');assert(!jump.hidden);assert.equal(scroll.scrollTop,200,'visibility update never steals reading scroll');
 const newer={...data,entries_seen:2,timeline:[...data.timeline,{kind:'assistant',sequence:2,text:'Second'}],history_entries:[...data.history_entries,{kind:'assistant',sequence:2,text:'Second'}]};w.T.renderDetail(newer,view);await tick();assert.equal(scroll.scrollTop,200,'reconciled history retains reader position');jump.click();await tick();assert.equal(scroll.scrollTop,height);assert.equal(scroll._readingHistory,false);assert(jump.hidden);
 height=2600;scroll.scrollTop=2200;scroll.dispatchEvent(new w.Event('scroll'));await tick();assert(jump.hidden,'follow-at-bottom is not interrupted');scroll.scrollTop=200;scroll.dispatchEvent(new w.Event('scroll'));await tick();assert(!jump.hidden);w.T.setPage('accounts');await tick();assert(jump.hidden,'non-chat pages never expose jump');
 // Real owned controller factory and its actual search-return action, with synthetic transport only.
 const ownedState={version:1,threads:[{id:ids.a,title:'Owned',status:'idle',messages:[{id:'owned-message',role:'assistant',text:'Latest owned reply'}]}],pending:[]},posts=[];
 w.fetch=async(url,options={})=>{if(options.body){posts.push({url,body:JSON.parse(options.body)});return{ok:true,json:async()=>({csrf:'fixture'})};}if(String(url).endsWith('/status'))return{ok:true,json:async()=>({local:true,authenticated:true,csrf:'fixture'})};return{ok:true,json:async()=>structuredClone(ownedState)};};
 w.T.setPage('tasks');w.eval(fs.readFileSync(root+'control.js','utf8'));await tick();await tick();const host=d.getElementById('controlled-detail');w.monitorControl.embed(host,ids.a);w.chatShell.select(ids.a);await tick();
 const timeline=host.querySelector('.control-timeline');assert(timeline);Object.defineProperties(timeline,{clientHeight:{configurable:true,get:()=>400},scrollHeight:{configurable:true,get:()=>1800}});timeline.scrollTop=100;timeline.getBoundingClientRect=()=>({bottom:600});
 const fragment=d.createDocumentFragment();fragment.append(d.createTextNode('Older search result'));w.monitorControl.showSearchContext(ids.a,fragment);timeline.dispatchEvent(new w.Event('scroll'));await tick();assert(timeline.querySelector('.control-search-context'));assert(!jump.hidden);jump.click();await tick();assert(!timeline.querySelector('.control-search-context'));assert.equal(timeline.scrollTop,1800);assert(jump.hidden);assert.equal(scroll.scrollTop,200,'owned action does not scroll old readonly pane');assert.equal(posts.filter(p=>p.body.action).length,0,'jump performs no native action or inference');
 console.log('PASS chat navigation actual renderer/shell: mirrored identity+SVG folds, icon-only accessible header, readonly reconciliation reader retention and explicit bottom jump, owned search return/bottom, non-chat hidden');
}finally{w.dispatchEvent(new w.Event('pagehide'));dom.window.close();}}
baseRegressions().then(chatNavigationRegression).then(keyboardAnswerRegression).then(dialogBackdropRegression).then(viewportLayoutRegression).then(settingsUpdates).then(nativeAndroidUpdates).then(platformUpdateRegressions).then(agentPanel).then(agentPollingVisibilityRegression).then(filteredEmptyStateRegression).then(threadToolsRegression).then(agentViewOptionsRegression).then(requestPanelRaceRegression).then(notificationPreferences).then(navigationTransitions).then(preservedStateRoutes).then(mobileOverviewSplitRegression).then(unchangedOverlayRestoreRegression).then(fullControllerIntegration).then(mediumCardHistory).then(()=>console.log('PASS chat shell: visibility-scoped Agent polling and stale-response fencing, honest stable filtered-empty states, mobile overview list-only with preserved desktop split/filter/scroll and options fields, browser/native route Back restoration, unchanged overlay close skips page renders while retaining draft/focus/selection, dialog padding/backdrop, rotation and IME baseline, Agent panel/child navigation, per-platform SemVer APK updates, notification preferences, stable rendering and controller integration.')).catch(error=>{console.error(error);process.exitCode=1;});
