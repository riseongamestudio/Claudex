/* Real preference loading, catalog requests, listing and filter-badge regression. */
const assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const {JSDOM}=require('jsdom');
const root=path.join(__dirname,'../app');
const html=fs.readFileSync(path.join(root,'index.html'),'utf8');
const shell=fs.readFileSync(path.join(root,'chat-shell.js'),'utf8');
const now=Date.now()/1000;
const cli={id:'00000000-0000-0000-0000-000000000001',title:'CLI work',status:'running',last_activity:now};
const desktop={id:'00000000-0000-0000-0000-000000000002',title:'Main Desktop',desktop:true,status:'running',last_activity:now};

function setup(preference){
 const dom=new JSDOM(html,{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true,
  beforeParse(w){if(preference!==undefined)w.localStorage.setItem('codex-monitor-toolbar',preference);}});
 const w=dom.window;
 w.scrollTo=()=>{};w.matchMedia=()=>({matches:false,addEventListener(){}});
 w.monitorControl={owns:()=>false,getState:()=>({threads:[],pending:[]}),embed(){},newChat(){},pairPhone(){}};
 w.fixtureCatalog={now,window:'2d',accounts:[],pool_health:{},sessions:[cli,desktop]};
 w.fixtureRequests=[];w.fixtureDetails=[];
 w.eval(`
  window.sourceTest={settings,refreshCatalog:refresh,getSelected:()=>selected};
  startMonitor=function(){applyView();readHash();};refresh=async()=>{};
  api=async function(path,params){
   const source=params.get('source');fixtureRequests.push({path,source});
   const data=JSON.parse(JSON.stringify(fixtureCatalog));
   data.sessions=data.sessions.filter(row=>source==='all'||source==='desktop'&&row.desktop===true||source==='cli'&&!row.desktop);
   return data;
  };
  renderState=function(next){lastData=next;window.chatShell.update(next);};
  requestDetail=async function(view){fixtureDetails.push(view.id);};
 `);
 w.eval(fs.readFileSync(path.join(root,'view-options.js'),'utf8'));
 w.eval(shell);
 return {dom,w,d:w.document};
}

(async()=>{
 for(const [name,preference,source] of [
  ['fresh',undefined,'all'],['empty','{}','all'],['missing source','{"view":"rows"}','all'],
  ['invalid JSON','not-json','all'],['null JSON','null','all'],['array JSON','[]','all'],
  ['invalid source','{"source":"legacy-invalid"}','all'],['wrong source type','{"source":42}','all'],
  ['saved CLI','{"source":"cli","window":"invalid"}','cli'],
  ['saved Desktop','{"source":"desktop"}','desktop'],
 ]){
  const {dom,w,d}=setup(preference);
  try{
   assert.equal(w.sourceTest.settings.source,source,name+' resolves the intended source');
   assert.equal(d.getElementById('source').value,source,name+' source control agrees with settings');
   await w.sourceTest.refreshCatalog();
   assert.equal(w.fixtureRequests.length,1);
   assert.equal(w.fixtureRequests[0].path,'/api/state');
   assert.equal(w.fixtureRequests[0].source,source,name+' sends the same source to catalog API');
   const expected=source==='all'?[cli.id,desktop.id]:[source==='cli'?cli.id:desktop.id];
   const listed=selector=>Array.from(d.querySelectorAll(selector),element=>element.dataset.session).sort();
   assert.deepEqual(listed('.chat-list-row'),expected.slice().sort(),name+' sidebar displays the expected CLI/Desktop chats');
   assert.deepEqual(listed('#overview-collection .card'),expected.slice().sort(),name+' all-sessions cards agree');
   const badge=d.querySelector('.overview-toolbar .view-options-filter .view-options-badge');
   assert.equal(badge.hidden,source==='all',name+' source restriction is visible as an active filter');
   if(source!=='all'){
    assert.equal(badge.textContent,'1');
    assert.equal(JSON.parse(w.localStorage.getItem('codex-monitor-toolbar')).source,source,'explicit saved selection is not migrated');
    const outside=source==='cli'?desktop:cli;
    w.chatShell.choose(outside.id);w.chatShell.detailRendered({...outside,cwd:'D:/fixture'});
    w.chatShell.update(JSON.parse(JSON.stringify(w.fixtureCatalog)));
    assert.equal(w.sourceTest.getSelected(),outside.id,'direct selection outside source filter stays selected');
    assert.equal(d.getElementById('shell-chat-title').textContent,outside.title);
    assert.equal(w.sourceTest.settings.source,source,'opening excluded chat does not reset explicit source choice');
    assert.equal(d.querySelector('.chat-list-row[data-session="'+outside.id+'"]'),null,'direct selection does not override the rail filter');
   }
  }finally{dom.window.close();}
 }
 console.log('PASS source defaults: fresh/missing/corrupt preferences include CLI+Desktop, real catalog source and badge agree, explicit CLI/Desktop persist, excluded selection still opens');
})().catch(error=>{console.error(error);process.exitCode=1;});
