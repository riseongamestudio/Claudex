const fs=require('fs'),assert=require('assert/strict'),path=require('path'),{JSDOM}=require('jsdom');
const code=fs.readFileSync(path.join(__dirname,'../app/accounts.js'),'utf8');
const now=1800000000,settings={view:'split',density:'full',sort:'activity',group:'project',search:'',status:'all'};
const accounts=[
 {key:'b',account:'Beta',title:'Workspace beta',workspace:'Studio one',plan:'PLUS',registered:true,weekly_percentage:0,hourly_percentage:80,speed_tps:10,auth_checked_at:now-20,auth_error:true},
 {key:'a',account:'Alpha',workspace:'Studio one',plan:'TEAM',registered:true,weekly_percentage:35,hourly_percentage:30,speed_tps:31.5,auth_checked_at:now-20,auth_error:false},
 {key:'g',account:'Gamma',title:'Workspace gamma',workspace:null,plan:null,registered:true,weekly_percentage:null,hourly_percentage:null,auth_checked_at:now-1400,auth_error:true},
 {key:'d',account:'Delta',workspace:'Studio two',plan:'TEAM',registered:true,weekly_percentage:100,hourly_percentage:0,speed_tps:18,auth_checked_at:now-20,auth_error:false,meta_stale:true},
 {key:'private',account:'Removed',registered:false,weekly_percentage:100,hourly_percentage:100},
];
function setup(saved,width=1280){
 const dom=new JSDOM('<input id="search"><section id="accounts-workspace"><div id="accounts-table" class="account-table"></div><p class="accounts-caption">Quota note</p></section>',{url:'http://127.0.0.1:8765/',runScripts:'outside-only'}),w=dom.window;
 w.matchMedia=()=>({matches:width<=760});w.settings=structuredClone(settings);w.localStorage.setItem('codex-monitor',JSON.stringify(settings));if(saved)w.localStorage.setItem('codex-monitor-accounts',saved);w.eval(code);
 const data={now,accounts:structuredClone(accounts)},render=()=>w.renderAccounts(data);
 const active=()=>w.document.querySelector('#accounts-table [data-account-key]:not([hidden])')?.parentElement;
 const order=()=>[...active().children].map(row=>row.dataset.accountKey);
 const change=(key,value)=>{const select=w.document.getElementById('accounts-'+key);select.value=value;select.dispatchEvent(new w.Event('change'));};
 const view=value=>w.document.querySelector(`[data-account-view="${value}"]`).click();
 return{dom,w,data,render,order,change,view};
}
function changes(w,fn){const obs=new w.MutationObserver(()=>{});obs.observe(w.document.body,{subtree:true,attributes:true,childList:true,characterData:true});fn();const records=obs.takeRecords();obs.disconnect();return records;}
for(const width of [360,411]){
 const {dom,w,render,view}=setup(undefined,width);
 try{
  render();assert.equal(w.document.getElementById('accounts-table').dataset.accountView,'list','Unsaved phone layout exposes all fields without table scrolling');
  const row=w.document.querySelector('.account-item[data-account-key="a"]');assert(row);assert(row.querySelector('.account-hourly'));assert(row.querySelector('.account-weekly'));assert(row.querySelector('.auth-pill'));assert(row.querySelector('.quota-hourly'),'Responsive layout retains semantic quota track');
  w.matchMedia=()=>({matches:false});render();assert.equal(w.document.getElementById('accounts-table').dataset.accountView,'list','Resize does not reset current layout');
  view('table');const saved=w.localStorage.getItem('codex-monitor-accounts'),restored=setup(saved,width);try{restored.render();assert.equal(restored.w.document.getElementById('accounts-table').dataset.accountView,'table','Explicit table preference wins over mobile default');}finally{restored.dom.window.close();}
 }finally{dom.window.close();}
}
{
 const {dom,w,data,render,order,change,view}=setup();
 try{
  render();assert.deepEqual(order(),['a','b','d','g']);assert.equal(w.document.querySelectorAll('tbody tr').length,4);
  const table=w.document.querySelector('table'),row=w.document.querySelector('[data-account-key="a"]');
  assert.equal(changes(w,()=>{for(let i=0;i<20;i++){data.now=now+i;render();}}).length,0,'unchanged background polls write no DOM');
  change('sort','hourly');assert.deepEqual(order(),['d','a','b','g']);w.document.querySelector('.accounts-direction').click();assert.deepEqual(order(),['b','a','d','g'],'unknown quota stays last descending');
  change('sort','weekly');assert.deepEqual(order(),['d','a','b','g']);w.document.querySelector('.accounts-direction').click();assert.deepEqual(order(),['b','a','d','g']);
  change('sort','auth');assert.deepEqual(order(),['b','g','a','d'],'fresh auth errors, unknown, authenticated');w.document.querySelector('.accounts-direction').click();assert.deepEqual(order(),['a','d','g','b']);
  assert.equal(w.document.querySelector('[data-account-key="a"]'),row,'sort reorders the existing keyed row');
  view('list');assert(table.hidden);const card=w.document.querySelector('.account-item[data-account-key="a"]');assert(card);assert.equal(w.document.querySelector('.accounts-items').hidden,false);
  view('cards');assert.equal(w.document.getElementById('accounts-table').dataset.accountView,'cards');assert.equal(w.document.querySelector('.account-item[data-account-key="a"]'),card,'list/cards share the same keyed articles');
  change('density','compact');assert.equal(w.document.getElementById('accounts-table').dataset.accountDensity,'compact');
  const focused=w.document.getElementById('accounts-sort');focused.focus();data.accounts[1].hourly_percentage=27;render();assert.equal(w.document.activeElement,focused);assert.equal(w.document.querySelector('.account-item[data-account-key="a"]'),card);assert(card.querySelector('.account-hourly').textContent.includes('27%'));
  assert(w.document.querySelector('.account-item[data-account-key="b"] .account-hourly').title.includes('hết tuần'),'preserve unusable 5h explanation');
  assert.equal(changes(w,render).length,0);
  w.document.getElementById('search').value='workspace GAMMA';render();assert.deepEqual(order(),['g'],'existing search matches workspace/title, case insensitive');
  w.document.getElementById('search').value='no-match';render();assert.equal(w.document.querySelector('#accounts-table>.empty').hidden,false);assert.equal(changes(w,render).length,0,'empty search remains stable');
  w.document.getElementById('search').value='';render();assert.equal(w.document.querySelector('#accounts-table>.empty').hidden,true);
  assert.deepEqual(w.settings,settings,'account options never change task settings');assert.equal(w.localStorage.getItem('codex-monitor'),JSON.stringify(settings),'task preference storage untouched');
  const saved=w.localStorage.getItem('codex-monitor-accounts'),restored=setup(saved);
  try{restored.render();assert.equal(restored.w.document.getElementById('accounts-table').dataset.accountView,'cards');assert.equal(restored.w.document.getElementById('accounts-table').dataset.accountDensity,'compact');assert.equal(restored.w.document.getElementById('accounts-sort').value,'auth');assert.equal(restored.w.document.querySelector('.accounts-direction').getAttribute('aria-label'),'Giảm dần');assert.deepEqual(restored.order(),['a','d','g','b']);}finally{restored.dom.window.close();}
  data.now=now+1300;render();assert.equal(w.document.querySelector('.account-item[data-account-key="a"] .auth-pill').textContent,'Chưa rõ','auth freshness remains live');
  view('table');assert.equal(w.document.querySelector('table'),table,'view changes preserve the table itself');assert.equal(w.document.querySelector('tbody [data-account-key="a"]').querySelector('.account-hourly .account-quota>span').textContent,'27%');
 }finally{dom.window.close();}
}
{
 const {dom,w,data,render}=setup('{"view":"garbage","density":"dense","sort":"__proto__","direction":"up"}');
 try{data.accounts[0].account='<img src=x onerror=alert(1)>';render();assert.equal(w.document.querySelector('.account-name').querySelector('img'),null);assert.equal(w.document.getElementById('accounts-table').dataset.accountView,'table');assert.equal(w.document.getElementById('accounts-sort').value,'name');assert.equal(w.document.querySelector('.accounts-direction').getAttribute('aria-label'),'Tăng dần');}finally{dom.window.close();}
}
{
 const {dom,w,data,render,order}=setup();
 const filter=(key,value)=>{const select=w.document.getElementById('accounts-filter-'+key);select.value=value;select.dispatchEvent(new w.Event('change'));};
 const clear=()=>w.document.querySelector('.accounts-clear-filters').click();
 try{
  render();assert.equal(w.document.querySelector('.accounts-result-count').textContent,'4 tài khoản');assert.equal(w.document.querySelector('.accounts-filters').open,false);
  assert.deepEqual([...w.document.getElementById('accounts-filter-workspace').options].map(x=>x.textContent),['Tất cả workspace','Không rõ workspace','Studio one','Studio two'],'use the explicit workspace field, never split the title');
  filter('workspace','value:Studio one');assert.deepEqual(order(),['a','b']);filter('plan','value:TEAM');assert.deepEqual(order(),['a']);
  filter('account','a');filter('auth','ok');filter('quota','available');assert.deepEqual(order(),['a']);assert.equal(w.document.querySelector('.accounts-filter-count').textContent,'5');assert.equal(w.document.querySelector('.accounts-result-count').textContent,'1 / 4 tài khoản');
  const selected=w.document.getElementById('accounts-filter-workspace');selected.focus();assert.equal(changes(w,()=>{for(let i=0;i<20;i++)render();}).length,0,'combined filters do not churn options or rows on background polls');assert.equal(w.document.activeElement,selected);
  const restored=setup(w.localStorage.getItem('codex-monitor-accounts'));try{restored.render();assert.deepEqual(restored.order(),['a']);assert.equal(restored.w.document.getElementById('accounts-filter-workspace').value,'value:Studio one');assert.equal(restored.w.document.querySelector('.accounts-filter-count').textContent,'5');}finally{restored.dom.window.close();}
  filter('workspace','value:Studio two');assert.equal(w.document.querySelectorAll('tbody tr').length,0,'account and workspace combine rather than replace each other');assert.equal(w.document.querySelector('.accounts-result-count').textContent,'0 / 4 tài khoản');
  clear();assert.deepEqual(order(),['a','b','d','g']);assert.equal(w.document.querySelector('.accounts-filter-count').hidden,true);assert(w.document.querySelector('.accounts-clear-filters').disabled);
  filter('quota','available');assert.deepEqual(order(),['a'],'5h left but an exhausted week cannot match both-quota availability');filter('auth','error');assert.equal(w.document.querySelectorAll('tbody tr').length,0);
  clear();filter('quota','weekly-empty');assert.deepEqual(order(),['b']);filter('quota','hourly-empty');assert.deepEqual(order(),['d']);filter('quota','unknown');assert.deepEqual(order(),['g']);filter('quota','stale');assert.deepEqual(order(),['d']);
  clear();filter('workspace','missing');filter('plan','missing');filter('auth','unknown');assert.deepEqual(order(),['g'],'missing metadata and stale authentication have explicit filters');
  clear();filter('workspace','value:Studio one');data.accounts=data.accounts.map(account=>({...account,workspace:'Renamed workspace'}));render();assert.equal(w.document.querySelectorAll('tbody tr').length,0,'disappearing filter choices do not silently widen results');assert.equal(selected.value,'value:Studio one');assert.equal(selected.selectedOptions[0].textContent,'Đã chọn · không còn dữ liệu');assert.equal(changes(w,render).length,0,'missing selected options remain stable');
  clear();assert.deepEqual(order(),['a','b','d','g']);assert.equal([...selected.options].some(o=>o.value==='value:Studio one'),false,'clearing removes the stale retained choice');
  w.document.getElementById('search').value='Gamma';render();filter('plan','value:TEAM');assert.equal(w.document.querySelectorAll('tbody tr').length,0);clear();assert.deepEqual(order(),['g'],'clear account filters preserves the existing search');assert.equal(w.document.getElementById('search').value,'Gamma');
  assert.deepEqual(w.settings,settings);assert.equal(w.localStorage.getItem('codex-monitor'),JSON.stringify(settings));
 }finally{dom.window.close();}
}
{
 const {dom,w,data,render,view}=setup();
 try{
  const account=data.accounts.find(a=>a.key==='a');
  for(const mode of ['table','list','cards']){
   render();view(mode);
   for(const [weekly,hourly,green,blocked]of [[1,100,7,93],[1,84,7,77],[0,84,0,84],[100/7,100,100,0],[2,10,10,0],[0.5,20,3.5,16.5],[0,0,0,0]]){
    Object.assign(account,{weekly_percentage:weekly,hourly_percentage:hourly});render();
    const container=w.document.querySelector(mode==='table'?'tbody':'.accounts-items');
    const fill=container.querySelector('[data-account-key="a"] .account-hourly .quota-fill');
    const total=Number(fill.style.getPropertyValue('--quota')),stop=Number(fill.style.getPropertyValue('--usable-percent'));
    assert.equal(total,hourly);assert(Math.abs(total*stop/100-green)<1e-8,`${mode}: green width relative to full track`);
    assert(Math.abs(total-total*stop/100-blocked)<1e-8,`${mode}: excess plus green equals 5h remaining`);
    assert(fill.classList.contains('quota-hourly'));
    const weeklyFill=container.querySelector('[data-account-key="a"] .account-weekly .quota-fill');
    assert(!weeklyFill.classList.contains('quota-hourly'),'weekly meter keeps its original color');
   }
   Object.assign(account,{weekly_percentage:null,hourly_percentage:80});render();
   assert(w.document.querySelector(mode==='table'?'tbody':'.accounts-items').querySelector('[data-account-key="a"] .account-hourly .quota-fill').classList.contains('quota-unknown'));
  }
 }finally{dom.window.close();}
}
{
 const {dom,w,data,render,view,change,order}=setup();
 try{
  const account=data.accounts.find(a=>a.key==='a');
  for(const mode of ['table','list','cards']){
   view(mode);
   for(const [weekly,effective]of [[1,7],[100,700],[0,0],[0.5,3.5]]){
    Object.assign(account,{hourly_window_present:false,weekly_window_present:true,hourly_percentage:90,weekly_percentage:weekly});render();
    const container=w.document.querySelector(mode==='table'?'tbody':'.accounts-items'),cell=container.querySelector('[data-account-key="a"] .account-hourly'),fill=cell.querySelector('.quota-fill');
    assert(cell.textContent.includes(effective.toLocaleString('vi-VN')+'% quy đổi'),`${mode}: explicit converted amount, including >100%`);
    assert(fill.classList.contains('quota-converted'));assert.equal(Number(fill.style.getPropertyValue('--quota')),weekly,'converted track uses full weekly-equivalent capacity');
    assert(cell.title.includes('Không có cửa sổ 5h'));
    assert.equal(changes(w,render).length,0,'converted rows retain stable DOM');
   }
   Object.assign(account,{hourly_window_present:undefined,hourly_percentage:null,weekly_percentage:100});render();
   let cell=w.document.querySelector(mode==='table'?'tbody':'.accounts-items').querySelector('[data-account-key="a"] .account-hourly');
   assert(!cell.textContent.includes('quy đổi')&&cell.textContent.includes('—'),'unknown window is not fabricated');
   Object.assign(account,{hourly_window_present:false,weekly_percentage:null});render();
   cell=w.document.querySelector(mode==='table'?'tbody':'.accounts-items').querySelector('[data-account-key="a"] .account-hourly');
   assert(cell.querySelector('.quota-fill').classList.contains('quota-unknown'));
   assert(!cell.textContent.includes('700'));
  }
  Object.assign(account,{hourly_window_present:false,weekly_percentage:100});render();view('table');change('sort','hourly');
  assert.equal(order().at(-1),'g','unknown allowance sorts after the known equivalent amount');
  assert(order().indexOf('a')>order().indexOf('b'),'700 equivalent sorts above a genuine 80% window');
 }finally{dom.window.close();}
}
console.log('PASS accounts: genuine weekly-limited segments, explicit weekly-only equivalents up to700%, unknown metadata, table/list/cards, stable keyed rendering and filters.');
