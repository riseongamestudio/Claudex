const assert=require('assert/strict'),fs=require('fs'),path=require('path'),{JSDOM}=require('jsdom');
const root=path.join(__dirname,'../app/'),html=fs.readFileSync(root+'index.html','utf8');
const dom=new JSDOM(html,{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window;
try{
 w.scrollTo=()=>{};w.matchMedia=()=>({matches:true,addEventListener(){}});
 w.monitorControl={owns:()=>false,getState:()=>({threads:[],pending:[]}),embed(){},observeThreadState(){}};
 w.eval('startMonitor=function(){};refresh=async()=>{};window.FailureQA={renderUnit,filterSessions,setPage};');
 w.eval(fs.readFileSync(root+'view-options.js','utf8'));w.eval(fs.readFileSync(root+'chat-shell.js','utf8'));
 const now=Date.now()/1000,id='00000000-0000-0000-0000-000000000001',message="You've hit your usage limit. <script>untrusted()</script>",code='usage_limit_exceeded';
 const session={id,title:'Main',status:'failed',desktop:true,last_activity:now,turn_status:'failed',turn_error:{message,code,turn_id:'actual-turn'},model:'test'};
 const data={now,sessions:[session],accounts:[],pending:[],pool_health:{}};
 w.eval("settings.source='all';");w.chatShell.update(data);w.eval("setPage('tasks');");w.chatShell.select(id);
 const banner=w.document.querySelector('.shell-turn-notice');
 assert(!banner.hidden);assert(banner.textContent.includes(message));assert(banner.textContent.includes(code));assert(!banner.querySelector('script'));assert(!banner.querySelector('.spinner'));
 const row=w.document.querySelector('.chat-list-row');assert(row.classList.contains('failed'));assert.equal(row.querySelector('.chat-list-meta').textContent,'Lỗi');
 const unit=w.FailureQA.renderUnit({kind:'error',text:message,code,sequence:99},id);assert(unit.classList.contains('chat-turn-error'));assert.equal(unit.getAttribute('role'),'status');assert(unit.textContent.includes(message));assert(!unit.querySelector('script'));
 assert.equal(w.FailureQA.filterSessions([session],{status:'active',source:'all',search:''},now).length,1,'recent failures remain in the active list');
 for(const status of ['blocked','cancelled']){session.status=status;w.chatShell.update(data);assert(!banner.hidden);assert.equal(banner.dataset.state,status);}
 session.status='running';session.turn_error=null;w.chatShell.update(data);assert(banner.hidden,'new turn removes historical failure banner');
 // A managed thread may have no indexed rollout metadata yet.
 const controlledId='00000000-0000-0000-0000-000000000002';
 const controlled={id:controlledId,title:'Managed only',status:'failed',turn_status:'failed',turn_error:{message:'Managed exact failure',code:'managed_failure'}};
 const deliver=thread=>w.dispatchEvent(new w.CustomEvent('monitor-control-state',{detail:{threads:[thread],pending:[]}}));
 deliver(controlled);w.chatShell.select(controlledId);
 assert(!banner.hidden);assert(banner.textContent.includes('Managed exact failure'));assert(banner.textContent.includes('managed_failure'),'control-only turn metadata reaches visible banner');
 // Explicit null clears an indexed old failure rather than restoring it via fallback.
 data.sessions.push({...controlled,turn_error:{message:'Old indexed failure',code:'old_indexed_error'}});w.chatShell.update(data);
 deliver({...controlled,turn_status:null,turn_error:null});
 assert(!banner.textContent.includes('Old indexed failure'));assert(!banner.textContent.includes('managed_failure'));assert(banner.querySelector('p').hidden);assert(banner.querySelector('code').hidden);
 deliver({...controlled,status:'running',turn_status:'running',turn_error:null});assert(banner.hidden);
 console.log('PASS terminal failure UI: visible exact reason/code, escaped timeline, failed/blocked/cancelled list+banner, recent filter and running recovery');
}finally{w.close();}
