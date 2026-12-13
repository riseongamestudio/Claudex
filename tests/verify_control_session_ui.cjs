/** Real controller with counted presentation calls; no network or device use. */
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(path.join(__dirname,'../app/control.js'),'utf8'),id='00000000-0000-0000-0000-000000000001';
const counted=['showIntent','showChat','render','renderMessages','renderRequests','renderState'];
let code=source;
for(const name of counted){const start=code.indexOf('function '+name+'('),brace=code.indexOf('{',start);assert(start>=0);code=code.slice(0,brace+1)+'window.SessionCounts.'+name+'++;'+code.slice(brace+1);}
const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
async function fixture(){
 const dom=new JSDOM('<body><div class="topbar"></div><div id="host"></div></body>',{url:'http://127.0.0.1:8765/',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window,d=w.document;
 w.matchMedia=()=>({matches:true});w.HTMLElement.prototype.scrollIntoView=()=>{};w.SessionCounts=Object.fromEntries(counted.map(name=>[name,0]));
 const timeout=w.setTimeout.bind(w);w.setTimeout=(fn,ms,...args)=>ms===1000||ms===5000?999999:timeout(fn,ms,...args);
 const calls=[],gates=[],state={version:1,threads:[{id,title:'Warmed controller',status:'idle',messages:[{id:'message',role:'assistant',text:'Retained message'}]}],pending:[{key:'question',thread_id:id,state:'pending',method:'item/tool/requestUserInput',params:{questions:[{id:'answer',question:'Keep this reply?'}]}}]};
 let session={local:true,authenticated:true,csrf:'fixture'},hold=false,statusError=false,resource401=false;
 w.fetch=async(url,options={})=>{
  const route=new URL(url,w.location).pathname;calls.push({route,method:options.method,body:options.body,csrf:options.headers?.['X-Monitor-CSRF']});
  if(route.endsWith('/status')){const captured={...session};if(hold)await new Promise(resolve=>gates.push(resolve));if(statusError)throw new TypeError('Status unavailable');return{ok:true,json:async()=>captured};}
  if(route.endsWith('/login')){session={...session,authenticated:true,csrf:'reauthenticated'};return{ok:true,json:async()=>({csrf:session.csrf})};}
  if(route.endsWith('/unpair')){session={...session,authenticated:false,csrf:''};return{ok:true,json:async()=>({unpaired:true})};}
  if(route.endsWith('/state'))return{ok:true,json:async()=>new URL(url,w.location).searchParams.get('version')==='1'?{version:1,unchanged:true}:structuredClone(state)};
  if(resource401)return{ok:false,status:401,json:async()=>({error:'Session revoked'})};
  return{ok:true,json:async()=>({questions:true,completions:true,requests:[],read:true})};
 };
 w.eval(code);await tick();await tick();const host=d.getElementById('host');w.monitorControl.embed(host,id);await tick();await tick();
 return{dom,w,d,host,calls,counts:w.SessionCounts,reset(){calls.length=0;for(const name of counted)w.SessionCounts[name]=0;},hold(){hold=true;},release(){hold=false;for(const release of gates.splice(0))release();},session(value){session={...session,...value};},statusError(value){statusError=value;},resource401(value){resource401=value;},close(){dom.window.close();}};
}
const count=(f,suffix)=>f.calls.filter(call=>call.route.endsWith(suffix)).length;
(async()=>{
 {
  const f=await fixture();try{
   const {w,d,host}=f,input=host.querySelector('.control-composer textarea'),reply=host.querySelector('.control-request textarea'),form=reply.closest('.control-request'),message=host.querySelector('[data-message]');
   reply.value='Unsent answer';reply.focus();reply.setSelectionRange(2,7);input.value='Unsent message';
   let geometryReads=0;const timeline=host.querySelector('.control-timeline');for(const name of ['scrollHeight','clientHeight'])Object.defineProperty(timeline,name,{configurable:true,get(){geometryReads++;return name==='scrollHeight'?500:200;}});
   f.reset();f.hold();const utilities=Promise.all([w.monitorControl.petSettings(),w.monitorControl.desktopSettings(),w.monitorControl.notificationSettings(),w.monitorControl.markRead(id,'revision1')]);
   assert.equal(count(f,'/status'),1,'concurrent utilities retain one shared status revalidation');f.release();await utilities;await tick();
   assert.equal(count(f,'/state'),0,'unchanged utility auth does not force a state poll');assert(counted.every(name=>f.counts[name]===0),'unchanged utility auth performs no presentation/render calls');assert.equal(geometryReads,0);
   assert.equal(reply.closest('.control-request'),form);assert.equal(d.activeElement,reply);assert.equal(reply.value,'Unsent answer');assert.equal(reply.selectionStart,2);assert.equal(reply.selectionEnd,7);assert.equal(input.value,'Unsent message');assert.equal(host.querySelector('[data-message]'),message);
   f.reset();await w.monitorControl.markRead(id,'revision2');assert.equal(count(f,'/status'),1,'a later utility call still revalidates every time');assert.equal(count(f,'/pet/read'),1);assert.equal(count(f,'/state'),0);
   w.monitorControl.newChat();await tick();const create=d.querySelector('.control-create'),first=create.querySelector('textarea');first.value='Keep new-chat first message';first.focus();first.setSelectionRange(5,12);f.reset();
   await w.monitorControl.markRead(id,'revision3');await w.monitorControl.notificationSettings();
   assert(create.isConnected,'background read/settings checks must not dismiss the create form');assert.equal(d.querySelectorAll('.control-create').length,1);assert.equal(first.value,'Keep new-chat first message');assert.equal(d.activeElement,first);assert.equal(first.selectionStart,5);assert.equal(first.selectionEnd,12);assert.equal(f.counts.showIntent,0);assert.equal(f.counts.render,0);
   w.monitorControl.pairPhone();await tick();const pair=d.querySelector('.control-pair');assert(pair);f.reset();await w.monitorControl.markRead(id,'revision4');assert(pair.isConnected,'background revalidation does not replace the pairing form');assert.equal(f.counts.showChat,0);
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   const {w,d}=f;f.session({local:false});await w.monitorControl.notificationSettings();f.reset();f.hold();
   const oldStatus=w.monitorControl.desktopSettings();await w.monitorControl.unpair();f.release();
   await assert.rejects(oldStatus,/Phiên kết nối đã thay đổi/);assert.equal(count(f,'/desktop'),0,'pre-unpair status cannot dispatch a utility after revocation');
   f.reset();await w.monitorControl.notificationSettings();assert(d.querySelector('.control-login'),'late status cannot restore revoked credentials');
   assert.equal(count(f,'/state'),0);assert.equal(f.calls.find(call=>call.route.endsWith('/notification-preferences')).method,'GET');
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   const {w,d}=f;f.session({local:false});await w.monitorControl.notificationSettings();f.reset();
   const originalFetch=w.fetch;let reply401;
   w.fetch=(url,options)=>String(url).endsWith('/notification-preferences')?new Promise(resolve=>reply401=()=>resolve({ok:false,status:401,json:async()=>({error:'Revoked'})})):originalFetch(url,options);
   const revoked=w.monitorControl.notificationSettings();await tick();f.hold();const oldStatus=w.monitorControl.markRead(id,'racing401');
   reply401();await assert.rejects(revoked,error=>error.status===401);assert(d.querySelector('.control-login'));f.release();
   await assert.rejects(oldStatus,/Phiên kết nối đã thay đổi/);assert.equal(count(f,'/pet/read'),0,'a status response older than401 cannot revive the session or write');assert(d.querySelector('.control-login'));
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   const {w,d}=f;w.monitorControl.newChat();const form=d.querySelector('.control-create'),draft=form.querySelector('textarea');draft.value='Retain on transient session-check failure';draft.focus();f.statusError(true);f.reset();
   await assert.rejects(w.monitorControl.markRead(id,'offline'),/Status unavailable/);assert(form.isConnected);assert.equal(draft.value,'Retain on transient session-check failure');assert.equal(d.activeElement,draft);assert.equal(count(f,'/pet/read'),0,'failed revalidation never dispatches the utility');assert.equal(count(f,'/state'),0);
   f.statusError(false);f.session({local:false,authenticated:false,csrf:''});await w.monitorControl.markRead(id,'revoked');assert(d.querySelector('.control-login'),'background auth loss presents login');assert(!form.isConnected);assert.equal(f.calls.findLast(call=>call.route.endsWith('/pet/read')).csrf,'','revoked session never reuses stale CSRF');
   f.session({authenticated:true,csrf:'renewed'});await w.monitorControl.markRead(id,'renewed');await tick();assert(!d.querySelector('.control-login'));assert(d.querySelector('.control-composer'),'successful reauthentication restores chat presentation');assert(count(f,'/state')>0,'auth transition resumes polling');
   f.resource401(true);await assert.rejects(w.monitorControl.notificationSettings({questions:false}),error=>error.status===401);assert(d.querySelector('.control-login'),'utility endpoint401 also clears auth and presents login');
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   const {w,d}=f;await w.monitorControl.unpair();f.reset();f.hold();
   const background=w.monitorControl.markRead(id,'background-first');assert.equal(count(f,'/status'),1);w.monitorControl.newChat();assert.equal(count(f,'/status'),1,'explicit presentation joins the background-first status request');f.release();await background;await tick();
   assert(d.querySelector('.control-create'),'coalesced explicit create intent wins after local reauthentication');assert.equal(count(f,'/login'),1,'unpaired local session follows the existing login route');assert.equal(count(f,'/state'),1,'one completed initialization starts one poll');assert.equal(f.counts.showIntent,1);
   assert.equal(f.calls.find(call=>call.route.endsWith('/pet/read')).csrf,'reauthenticated');
  }finally{f.close();}
 }
 console.log('PASS controller session revalidation: every-status coalescing, no warmed utility state/render/layout fanout, reply/create/pair draft+focus preservation, transient failure fail-closed, authloss/resource401, unpair/401 generation fencing, reauth and background-first explicit create intent');
})().catch(error=>{console.error(error);process.exitCode=1;});
