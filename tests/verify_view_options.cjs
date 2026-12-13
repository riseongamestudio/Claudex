const fs=require('fs'),path=require('path'),assert=require('assert/strict'),{JSDOM}=require('jsdom');
const shared=fs.readFileSync(path.join(__dirname,'../app/view-options.js'),'utf8'),accounts=fs.readFileSync(path.join(__dirname,'../app/accounts.js'),'utf8');
function setup(mobile){
 const dom=new JSDOM('<button id="before">Before</button><input id="search"><section id="accounts-workspace"><div id="accounts-table"></div></section><section id="overview"></section>',{url:'http://127.0.0.1:8765/',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window;
 let small=mobile;const media=new w.EventTarget();Object.defineProperty(media,'matches',{get:()=>small});w.matchMedia=()=>media;
 w.HTMLDialogElement.prototype.showModal=function(){this.setAttribute('open','');};w.HTMLDialogElement.prototype.close=function(){this.removeAttribute('open');this.dispatchEvent(new w.Event('close'));};
 w.eval(shared);w.eval(accounts);
 return {dom,w,resize(value){small=value;media.dispatchEvent(new w.Event('change'));}};
}
function changes(w,run){const observer=new w.MutationObserver(()=>{});observer.observe(w.document.body,{attributes:true,childList:true,characterData:true,subtree:true});run();const records=observer.takeRecords();observer.disconnect();return records;}
for(const mobile of [false,true]){
 const {dom,w,resize}=setup(mobile);
 try{
  const d=w.document,data={now:1800000000,accounts:[{key:'a',registered:true,account:'Alpha',workspace:'Studio',plan:'TEAM',weekly_percentage:80,hourly_percentage:30,auth_error:false,auth_checked_at:1800000000}]};
  w.renderAccounts(data);
  const root=d.querySelector('.view-options'),panel=d.querySelector('.view-options-panel'),view=d.getElementById('accounts-view'),sort=d.getElementById('accounts-sort'),density=d.getElementById('accounts-density'),button=root.querySelector('.view-options-filter');
  assert(root);assert.equal(root.querySelectorAll('.accounts-view-options').length,0,'shared account widget is native select, no segmented fallback');assert.equal(root.querySelector('.view-options-view select'),view);
  assert.equal(density.closest('dialog')===panel,mobile,'density lives in mobile sheet or desktop row');assert.equal(d.getElementById('accounts-filter-plan').closest('dialog'),panel);
  assert.equal(sort.closest('dialog')===panel,mobile,'mobile sort uses the existing options sheet instead of squeezing a third toolbar column');
  assert.equal(button.querySelector('span').textContent,'Tùy chọn','the action names both display/sort and filters');
  sort.value='weekly';sort.dispatchEvent(new w.Event('change'));assert.equal(JSON.parse(w.localStorage.getItem('codex-monitor-accounts')).sort,'weekly','sort still updates the existing preference from the sheet');
  view.value='cards';view.dispatchEvent(new w.Event('change'));assert.equal(d.getElementById('accounts-table').dataset.accountView,'cards');assert.equal(changes(w,()=>{for(let i=0;i<20;i++)w.renderAccounts(data);}).length,0);
  button.focus();button.click();assert(panel.open);assert.equal(button.getAttribute('aria-expanded'),'true');assert.equal(d.activeElement,panel.querySelector('.view-options-close'));
  const plan=d.getElementById('accounts-filter-plan');plan.focus();plan.value='value:TEAM';plan.dispatchEvent(new w.Event('change'));assert.equal(d.activeElement,plan);assert.equal(changes(w,()=>w.renderAccounts(data)).length,0);assert.equal(button.querySelector('.view-options-badge').textContent,'1');
  const close=panel.querySelector('.view-options-close');close.focus();panel.dispatchEvent(new w.KeyboardEvent('keydown',{key:'Tab',shiftKey:true,bubbles:true,cancelable:true}));assert.equal(d.activeElement,panel.querySelector('.accounts-clear-filters'),'Shift-Tab traps focus inside the sheet');
  plan.focus();panel.dispatchEvent(new w.KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));assert(!panel.open);assert.equal(d.activeElement,button);assert.equal(button.getAttribute('aria-expanded'),'false');
  button.click();panel.dispatchEvent(new w.Event('cancel',{cancelable:true}));assert(!panel.open);assert.equal(d.activeElement,button);
  button.click();panel.getBoundingClientRect=()=>({left:10,top:10,right:200,bottom:300});panel.dispatchEvent(new w.MouseEvent('click',{clientX:0,clientY:0,bubbles:true}));assert(!panel.open,'backdrop dismisses');
  const nodes=[view,sort,density,plan];resize(!mobile);for(const node of nodes)assert(node.isConnected);assert.equal(density.closest('dialog')===panel,!mobile,'breakpoint moves the same density node');
  assert.equal(sort.closest('dialog')===panel,!mobile,'breakpoint moves the same sort node without changing its identity/value');
  assert.equal(d.getElementById('accounts-sort'),sort);assert.equal(sort.value,'weekly');
  sort.value='hourly';sort.dispatchEvent(new w.Event('change'));assert.equal(JSON.parse(w.localStorage.getItem('codex-monitor-accounts')).sort,'hourly','the original listener survives reparenting');
  const label=(text,id)=>{const wrapper=d.createElement('label');wrapper.append(text);const select=d.createElement('select');select.id=id;select.innerHTML='<option>A</option>';wrapper.append(select);return wrapper;};
  const overview=w.createViewOptions({host:d.getElementById('overview'),title:'Hiển thị và bộ lọc phiên',view:label('Hiển thị','view'),sort:label('Sắp xếp','sort'),density:label('Mật độ','density')});
  const common=nodes=>[...nodes].filter(node=>!node.classList.contains('view-options-direction')&&!node.classList.contains('view-options-count')).map(node=>[...node.classList].find(name=>name.startsWith('view-options-')));
  assert.deepEqual(common(overview.root.children),common(root.children),'both surfaces use identical common control structure');
  assert.equal(d.getElementById('view').getAttribute('aria-label'),'Chế độ xem');assert.equal(d.getElementById('view').previousSibling.tagName,'SPAN','plain overview captions normalized to the shared label shape');
  assert.equal(d.getElementById('sort').getAttribute('aria-label'),'Sắp xếp','hidden desktop captions retain an explicit accessible name');assert.equal(d.getElementById('density').getAttribute('aria-label'),'Mật độ');
  overview.destroy();assert(!overview.panel.isConnected);assert(!overview.root.isConnected);
 }finally{dom.window.close();}
}
console.log('PASS shared view options: same native controls/order for accounts and overview; mobile sheet/desktop row; focus trapping/Escape/backdrop restore; stable nodes/breakpoints; filter badge; zero polling DOM churn.');
