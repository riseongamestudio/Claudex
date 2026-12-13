const assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const {JSDOM}=require('jsdom');
const root=process.env.MONITOR_TEST_APP_ROOT||path.join(__dirname,'../app'),html=fs.readFileSync(path.join(root,'index.html'),'utf8');
const shell=fs.readFileSync(path.join(root,'chat-shell.js'),'utf8'),css=fs.readFileSync(path.join(root,'chat-shell.css'),'utf8');
const now=Date.now()/1000,ids=['00000000-0000-0000-0000-000000000001','00000000-0000-0000-0000-000000000002','00000000-0000-0000-0000-000000000003'];
const base={now,accounts:[],pool_health:{},sessions:[
 {id:ids[0],title:'Alpha',project:'One',cwd:'D:/One',model:'m1',status:'running',last_activity:now-1,start:now-100,tokens:10,requests:2,errors:0},
 {id:ids[1],title:'Beta',project:'Two',cwd:'D:/Two',model:'m2',status:'idle',last_activity:now-5,start:now-200,tokens:100,requests:5,errors:3},
 {id:ids[2],title:'Desktop',project:'Two',cwd:'D:/Two',status:'running',last_activity:now,tokens:1000,desktop:true},
 {id:'00000000-0000-0000-0000-000000000004',title:'Desktop subagent',status:'running',last_activity:now,desktop:true,source:'subagent',parent_id:ids[2]},
 {id:'00000000-0000-0000-0000-000000000005',title:'CLI subagent',status:'running',last_activity:now,source:'subagent',parent_id:ids[0]},
 {id:'00000000-0000-0000-0000-000000000006',title:'Desktop side chat',status:'running',last_activity:now,desktop:true,auxiliary:true},
]};
function setup(storage={}){
 const dom=new JSDOM(html,{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true,
  beforeParse(w){for(const [key,value]of Object.entries(storage))w.localStorage.setItem(key,value);}}),w=dom.window,d=w.document;
 w.scrollTo=()=>{};w.matchMedia=()=>({matches:false,addEventListener(){}});w.HTMLElement.prototype.scrollIntoView=()=>{};
 const style=d.createElement('style');style.textContent=css;d.head.append(style);
 w.monitorControl={owns:()=>false,getState:()=>({threads:[],pending:[]}),embed(){},newChat(){},pairPhone(){}};
 w.eval(`startMonitor=function(){applyView();readHash();};refresh=async()=>{};window.T={settings,setPage,getSelected:()=>selected,getPage:()=>activePage,setData(next){lastData=next;window.chatShell.update(next);}};`);
 w.eval(fs.readFileSync(path.join(root,'view-options.js'),'utf8'));w.eval(fs.readFileSync(path.join(root,'chat-filters.js'),'utf8'));w.eval(shell);w.T.setData(structuredClone(base));
 const change=(id,value)=>{d.getElementById(id).value=value;d.getElementById(id).dispatchEvent(new w.Event('change',{bubbles:true}));};
 return {dom,w,d,change};
}
{
 const {dom,w,d,change}=setup();
 try{
  for(const id of ['sort','view','density','group','status','window','source']){
   const label=d.getElementById(id).closest('label');assert(label.closest(['sort','view','density'].includes(id)?'.overview-toolbar':'.view-options-panel'),id+' is reachable in the shared overview toolbar or its options');
   assert.equal(label.hidden,false);assert.notEqual(w.getComputedStyle(label).display,'none');
  }
  const cards=()=>[...d.querySelectorAll('#overview-collection .card')];
  change('sort','tokens');assert.deepEqual(cards().map(c=>c.dataset.session),[ids[2],ids[1],ids[0]],'actual card order changes across Desktop and CLI');
  change('group','project');assert.equal(d.querySelectorAll('#overview-collection details.group').length,2);
  change('group','none');change('status','idle');assert.deepEqual(cards().map(c=>c.dataset.session),[ids[1]]);
  change('status','all');change('source','all');assert.equal(cards().length,3);
  change('source','desktop');
  assert.deepEqual(cards().map(c=>c.dataset.session),[ids[2]],'Desktop source shows only native Desktop cards');
  assert.deepEqual([...d.querySelectorAll('.chat-list-row')].map(row=>row.dataset.session),[ids[2]],'sidebar uses the same source');
  assert.equal(JSON.parse(w.localStorage.getItem('codex-monitor-toolbar')).source,'desktop');
  change('source','all');
  change('view','rows');assert(d.querySelector('.overview-content.rows'));assert.equal(d.getElementById('workspace').hidden,true);
  change('view','split');assert(d.querySelector('.overview-content.split #workspace'));assert.equal(d.getElementById('workspace').hidden,false);
  cards()[0].click();assert.equal(w.T.getPage(),'overview','split selection stays on overview');assert.equal(w.T.getSelected(),ids[2]);
  assert.equal(d.getElementById('detail').hidden,false);assert.equal(d.getElementById('overlay').hidden,true);
  change('density','full');change('window','24h');
  const storage=JSON.parse(w.localStorage.getItem('codex-monitor-toolbar'));
  assert.equal(storage.sort,'tokens');assert.equal(storage.view,'split');assert.equal(storage.density,'full');assert.equal(storage.window,'24h');
  w.T.setPage('accounts');assert(d.getElementById('search').closest('.toolbar'));assert.equal(d.getElementById('workspace').parentElement,d.querySelector('.app-content'));
  w.T.setPage('overview');assert.equal(w.T.settings.view,'split');assert.equal(w.T.settings.density,'full');
  change('view','wall');assert.equal(d.getElementById('workspace').hidden,true);
  assert.equal(d.querySelectorAll('#sort').length,1,'one control and one listener target, never cloned controls');
 }finally{dom.window.close();}
}
{
 const storage={'codex-monitor-toolbar':JSON.stringify({view:'rows',density:'compact',sort:'title',group:'project',status:'idle',window:'1h',source:'all'})};
 const {dom,w,d}=setup(storage);
 try{
  for(const [key,value]of Object.entries(JSON.parse(storage['codex-monitor-toolbar'])))assert.equal(w.T.settings[key],value,key+' survives reload');
  assert.equal(d.querySelectorAll('#overview-collection .card').length,1);
 }finally{dom.window.close();}
}
console.log('PASS monitor preferences: visible controls, sorting/grouping/filtering, wall/rows/split, selection, navigation, persistence.');
