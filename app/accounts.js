/* Account presentation preferences are independent of conversation settings. */
(() => {
 'use strict';
 const host=document.getElementById('accounts-table'),workspace=document.getElementById('accounts-workspace');
 if(!host||!workspace)return;
 // Per-quota tooltips already explain availability. A permanent paragraph is
 // redundant and can be clipped when the responsive cards grow.
 workspace.querySelector('.accounts-caption')?.remove();
 const storageKey='codex-monitor-accounts',emptyFilters={account:'',workspace:'',plan:'',auth:'',quota:''},defaults={view:window.matchMedia?.('(max-width:760px)').matches?'list':'table',density:'normal',sort:'name',direction:'asc'};
 let preferences={...defaults,filters:{...emptyFilters}},lastData=null,lastQuery='',clockBase=0,clockStart=0,countdownTimer=null,activeEntries=[];
 try{const saved=JSON.parse(localStorage.getItem(storageKey)||'{}');for(const [key,allowed]of Object.entries({view:['table','list','cards'],density:['compact','normal','relaxed'],sort:['name','hourly','weekly','hourlyReset','weeklyReset','auth'],direction:['asc','desc']}))if(allowed.includes(saved?.[key]))preferences[key]=saved[key];for(const key of ['account','workspace','plan'])if(typeof saved?.filters?.[key]==='string'&&saved.filters[key].length<=1024)preferences.filters[key]=saved.filters[key];for(const[key,allowed]of Object.entries({auth:['','ok','error','unknown'],quota:['','available','hourly-empty','weekly-empty','unknown','stale']}))if(allowed.includes(saved?.filters?.[key]))preferences.filters[key]=saved.filters[key];}catch{}
 const rows=new Map(),cards=new Map(),collator=new Intl.Collator('vi',{numeric:true,sensitivity:'base'});
 const make=(tag,text,className)=>{const element=document.createElement(tag);if(text!==undefined)element.textContent=text;if(className)element.className=className;return element;};
 const text=(element,value)=>{if(element.textContent!==value)element.textContent=value;};
 const attr=(element,key,value)=>{if(element.getAttribute(key)!==value)element.setAttribute(key,value);};
 const hidden=(element,value)=>{if(element.hidden!==value)element.hidden=value;};
 const number=value=>Number.isFinite(value)?value.toLocaleString('vi-VN',{maximumFractionDigits:1}):'—';
 const quota=value=>Number.isFinite(value)&&value>=0&&value<=100?value:null;
 const time=value=>Number.isFinite(value)&&value>=0?new Date(value*1000).toLocaleString('vi-VN'):'chưa rõ';
 const epoch=value=>typeof value==='number'&&Number.isFinite(value)&&value>=0?value:null;
 const clockNow=()=>clockBase+(performance.now()-clockStart)/1000;
 function countdown(value,now){if(value===null)return 'Chưa rõ thời điểm reset';const seconds=Math.max(0,Math.ceil(value-now));if(seconds===0)return 'Đến hạn reset · chờ cập nhật';const days=Math.floor(seconds/86400),hours=Math.floor(seconds%86400/3600),minutes=Math.floor(seconds%3600/60),remaining=seconds%60;return 'Reset sau '+(days?days+' ngày ':'')+[hours,minutes,remaining].map(value=>String(value).padStart(2,'0')).join(':');}
 const toolbar=make('div',undefined,'accounts-controls'),viewGroup=make('div',undefined,'accounts-view-options');
 viewGroup.setAttribute('role','group');viewGroup.setAttribute('aria-label','Bố cục tài khoản');
 const viewButtons=new Map();
 for(const [value,label]of [['table','Bảng'],['list','Danh sách'],['cards','Thẻ']]){const button=make('button',label);button.type='button';button.dataset.accountView=value;button.onclick=()=>change('view',value);viewGroup.append(button);viewButtons.set(value,button);}
 const selectControl=(label,options,key)=>{const wrapper=make('label',undefined,'accounts-option'),caption=make('span',label),select=make('select');select.setAttribute('aria-label',label);select.id='accounts-'+key;for(const [value,name]of options){const option=make('option',name);option.value=value;select.append(option);}select.value=preferences[key];select.onchange=()=>change(key,select.value);wrapper.append(caption,select);return{wrapper,select};};
 const sort=selectControl('Sắp xếp',[['name','Tên tài khoản'],['hourly','5h còn'],['weekly','Tuần còn'],['hourlyReset','Reset 5h'],['weeklyReset','Reset tuần'],['auth','Đăng nhập']],'sort');
 const density=selectControl('Mật độ',[['compact','Gọn'],['normal','Vừa'],['relaxed','Thoáng']],'density');
 const direction=make('button',undefined,'accounts-direction');direction.type='button';direction.onclick=()=>change('direction',preferences.direction==='asc'?'desc':'asc');
 toolbar.append(viewGroup,sort.wrapper,direction,density.wrapper);workspace.insertBefore(toolbar,host);
 const filters=make('details',undefined,'accounts-filters'),filterSummary=make('summary'),filterTitle=make('span','Bộ lọc'),filterCount=make('span',undefined,'accounts-filter-count'),resultCount=make('span',undefined,'accounts-result-count'),filterFields=make('div',undefined,'accounts-filter-fields'),filterSelects=new Map();
 resultCount.setAttribute('role','status');resultCount.setAttribute('aria-live','polite');filterSummary.append(filterTitle,filterCount);filters.append(filterSummary,filterFields);toolbar.after(filters);toolbar.append(resultCount);
 const filterDefinitions={account:['Tài khoản','Tất cả tài khoản'],workspace:['Workspace','Tất cả workspace'],plan:['Gói','Tất cả gói'],auth:['Đăng nhập','Mọi trạng thái'],quota:['Hạn mức','Mọi hạn mức']};
 for(const[key,[label]]of Object.entries(filterDefinitions)){const wrapper=make('label'),caption=make('span',label),select=make('select');select.id='accounts-filter-'+key;select.setAttribute('aria-label',label+' · lọc tài khoản');select.onchange=()=>{preferences.filters[key]=select.value;save();if(lastData)render(lastData,lastQuery);};wrapper.append(caption,select);filterFields.append(wrapper);filterSelects.set(key,select);}
 const clearFilters=make('button','Xóa bộ lọc','accounts-clear-filters');clearFilters.type='button';clearFilters.onclick=()=>{preferences.filters={...emptyFilters};save();if(lastData)render(lastData,lastQuery);};filterFields.append(clearFilters);
 let sharedOptions=null;
 if(window.createViewOptions){const accountView=selectControl('Hiển thị',[['table','Bảng'],['list','Danh sách'],['cards','Thẻ']],'view');sharedOptions=window.createViewOptions({host:toolbar,title:'Hiển thị và bộ lọc tài khoản',view:accountView.wrapper,sort:sort.wrapper,direction,density:density.wrapper,filters:[filterFields],count:resultCount});toolbar.className='accounts-options-host';viewGroup.remove();filters.remove();}
 const table=make('table'),head=make('thead'),headRow=make('tr'),body=make('tbody'),items=make('div',undefined,'accounts-items'),empty=make('div','Không có tài khoản khớp tìm kiếm.','empty');
 for(const label of ['TÀI KHOẢN','TUẦN CÒN','5H CÒN','TỐC ĐỘ','ĐĂNG NHẬP']){const cell=make('th',label);cell.scope='col';headRow.append(cell);}head.append(headRow);table.append(head,body);host.replaceChildren(table,items,empty);
 function save(){try{localStorage.setItem(storageKey,JSON.stringify(preferences));}catch{}}
 function change(key,value){if(preferences[key]===value)return;preferences[key]=value;save();updateControls();if(lastData)render(lastData,lastQuery);}
 function options(key,values){
  const select=filterSelects.get(key),selection=preferences.filters[key],entries=[['',filterDefinitions[key][1]],...values];
  if(selection&&!entries.some(([value])=>value===selection))entries.push([selection,'Đã chọn · không còn dữ liệu']);
  const signature=JSON.stringify(entries);if(select._optionsSignature!==signature){select._optionsSignature=signature;const current=new Map([...select.options].map(option=>[option.value,option])),children=[];for(const[value,label]of entries){let option=current.get(value);if(!option){option=make('option');option.value=value;}text(option,label);children.push(option);}order(select,children);}
  if(select.value!==selection)select.value=selection;
 }
 function updateFilters(accounts){
  options('account',accounts.map(value=>[value.key,value.name]).sort((a,b)=>collator.compare(a[1],b[1])));
  for(const key of ['workspace','plan']){const values=[...new Set(accounts.map(value=>value[key]))];options(key,values.sort(collator.compare).map(value=>[value?'value:'+value:'missing',value||(key==='workspace'?'Không rõ workspace':'Không rõ gói')]));}
  options('auth',[['ok','Đã đăng nhập'],['error','Cần đăng nhập'],['unknown','Chưa rõ']]);
  options('quota',[['available','Còn cả 5h và tuần'],['hourly-empty','Hết 5h'],['weekly-empty','Hết tuần'],['unknown','Chưa rõ hạn mức'],['stale','Dữ liệu hạn mức cũ']]);
  const count=Object.values(preferences.filters).filter(Boolean).length;text(filterCount,count?String(count):'');hidden(filterCount,!count);sharedOptions?.setFilterCount(count);if(clearFilters.disabled!==!count)clearFilters.disabled=!count;
 }
 function updateControls(){
  attr(host,'data-account-view',preferences.view);attr(host,'data-account-density',preferences.density);
  const accountView=document.getElementById('accounts-view');if(accountView&&accountView.value!==preferences.view)accountView.value=preferences.view;
  for(const [value,button]of viewButtons)attr(button,'aria-pressed',String(value===preferences.view));
  if(sort.select.value!==preferences.sort)sort.select.value=preferences.sort;if(density.select.value!==preferences.density)density.select.value=preferences.density;
  text(direction,preferences.direction==='asc'?'↑':'↓');attr(direction,'aria-label',preferences.direction==='asc'?'Tăng dần':'Giảm dần');attr(direction,'title',preferences.direction==='asc'?'Tăng dần':'Giảm dần');
  hidden(table,preferences.view!=='table');hidden(items,preferences.view==='table');
 }
 function projection(account,now,index){
  const known=!!account.auth_checked_at&&now-account.auth_checked_at<=1200&&typeof account.auth_error==='boolean';
  const weekly=account.weekly_window_present===false?null:quota(account.weekly_percentage),converted=account.hourly_window_present===false;
  return {key:String(account.key||'unknown-'+index),historyKey:typeof account.key==='string'?account.key:null,name:String(account.account||account.header||account.title||'Không rõ tài khoản'),
   title:String(account.title||account.header||account.account||''),workspace:String(account.workspace||''),plan:String(account.plan||''),stale:!!account.meta_stale,
   hourly:converted?(weekly==null?null:weekly*7):quota(account.hourly_percentage),weekly,converted,hourlyReset:converted?null:epoch(account.hourly_reset_time),weeklyReset:epoch(account.weekly_reset_time),
   speed:Number.isFinite(account.speed_tps)?account.speed_tps:null,speedState:String(account.speed_state||'insufficient_samples'),speedLastSuccessAt:epoch(account.speed_last_success_at),speedN:Number.isFinite(account.speed_n)?account.speed_n:0,
   latestRequest:account.latest_request&&typeof account.latest_request==='object'?account.latest_request:null,requestRecent:account.request_recent===true,
   auth:known?(account.auth_error?'error':'ok'):'unknown',authTime:time(account.auth_checked_at)};
 }
 const entryObserver=typeof IntersectionObserver==='function'?new IntersectionObserver(values=>{for(const value of values)value.target._countdownVisible=value.isIntersecting;tickCountdown();scheduleCountdown();},{root:workspace}):null;
 function updateCountdown(entry,now){const account=entry.root._account;if(!account)return;for(const key of ['hourly','weekly']){const field=entry.metrics[key],absent=key==='hourly'&&account.converted;const reset=account[key+'Reset'];text(field.reset,absent?'Theo cửa sổ tuần':countdown(reset,now));attr(field.reset,'title',absent?'Không có cửa sổ 5h riêng':'Reset: '+time(reset));}}
 function visible(){return document.visibilityState!=='hidden'&&!workspace.hidden&&!workspace.closest('[hidden]');}
 function tickCountdown(){if(!visible())return;const now=clockNow();for(const entry of activeEntries)if(entry.root.isConnected&&(!entryObserver||entry.root._countdownVisible))updateCountdown(entry,now);}
 function scheduleCountdown(){if(countdownTimer!==null){clearTimeout(countdownTimer);countdownTimer=null;}if(!visible()||!activeEntries.some(entry=>(!entryObserver||entry.root._countdownVisible)&&['hourlyReset','weeklyReset'].some(key=>entry.root._account?.[key]!==null)))return;countdownTimer=setTimeout(()=>{countdownTimer=null;tickCountdown();scheduleCountdown();},1000);}
 document.addEventListener('visibilitychange',scheduleCountdown);const visibilityObserver=new MutationObserver(()=>{tickCountdown();scheduleCountdown();});visibilityObserver.observe(workspace,{attributes:true,attributeFilter:['hidden']});
 const historyDialog=make('dialog',undefined,'account-history-dialog'),historyHeading=make('h2','Yêu cầu theo tài khoản'),historyClose=make('button','Đóng'),historyStatus=make('p','','account-history-status'),historyBody=make('div',undefined,'account-history-body'),historyTop=make('div',undefined,'account-history-head'),historyWindow=make('select');
 historyHeading.id='account-history-heading';historyDialog.setAttribute('aria-labelledby',historyHeading.id);historyDialog.setAttribute('aria-modal','true');historyClose.type='button';historyClose.setAttribute('aria-label','Đóng lịch sử yêu cầu');historyWindow.setAttribute('aria-label','Khoảng lịch sử tài khoản');for(const[value,label]of[['1h','1 giờ'],['today','Hôm nay'],['24h','24 giờ'],['2d','2 ngày']]){const option=make('option',label);option.value=value;historyWindow.append(option);}historyWindow.value='2d';historyTop.append(historyHeading,historyWindow,historyClose);historyStatus.setAttribute('role','status');historyDialog.append(historyTop,historyStatus,historyBody);document.body.append(historyDialog);
 let historyTarget=null,historyGeneration=0,historyAbort=null,historyTrigger=null;
 function closeHistory(){historyGeneration++;historyAbort?.abort();if(historyDialog.open){if(typeof historyDialog.close==='function')historyDialog.close();else historyDialog.removeAttribute('open');}historyTarget=null;if(historyTrigger?.isConnected)historyTrigger.focus();}
 historyClose.onclick=closeHistory;historyDialog.addEventListener('cancel',event=>{event.preventDefault();closeHistory();});historyWindow.onchange=()=>loadHistory(0);
 let historyPointer=null;const historyOutside=event=>{const rect=historyDialog.getBoundingClientRect();return event.target===historyDialog&&(event.clientX<rect.left||event.clientX>rect.right||event.clientY<rect.top||event.clientY>rect.bottom);};historyDialog.addEventListener('pointerdown',event=>{historyPointer={id:event.pointerId,outside:historyOutside(event)};});historyDialog.addEventListener('pointerup',event=>{const dismiss=historyPointer?.id===event.pointerId&&historyPointer.outside&&historyOutside(event);historyPointer=null;if(dismiss)closeHistory();});historyDialog.addEventListener('pointercancel',()=>{historyPointer=null;});
 function openHistory(account,trigger){if(!account?.historyKey)return;historyTarget={key:account.historyKey,name:account.name};historyTrigger=trigger;historyBody.replaceChildren();text(historyHeading,'Yêu cầu · '+account.name);if(!historyDialog.open){if(typeof historyDialog.showModal==='function')historyDialog.showModal();else historyDialog.setAttribute('open','');}historyClose.focus();loadHistory(0);}
 async function loadHistory(offset){if(!historyTarget)return;historyAbort?.abort();historyAbort=new AbortController();const version=++historyGeneration,target=historyTarget,period=historyWindow.value;const params=new URLSearchParams({account_key:target.key,window:period,offset:String(offset),limit:'50'});text(historyStatus,'Đang tải yêu cầu…');historyBody.setAttribute('aria-busy','true');historyBody.hidden=true;try{const response=await fetch('/api/account-requests?'+params,{credentials:'same-origin',signal:historyAbort.signal,headers:{Accept:'application/json'}}),data=await response.json();if(version!==historyGeneration||historyTarget!==target||!historyDialog.open)return;if(!response.ok)throw new Error(data.error||'Không tải được yêu cầu.');if(data.account_key!==target.key||!Array.isArray(data.requests))throw new Error('Lịch sử trả về không đúng tài khoản.');text(historyStatus,number(data.request_total)+' yêu cầu · '+number(data.stats?.tokens)+' token · '+number(data.stats?.errors)+' lỗi');drawHistory(data);}catch(error){if(version!==historyGeneration||error.name==='AbortError')return;text(historyStatus,error.message||'Không tải được yêu cầu.');const retry=make('button','Thử tải lại');retry.type='button';retry.onclick=()=>loadHistory(offset);historyBody.replaceChildren(retry);}finally{if(version===historyGeneration){historyBody.hidden=false;historyBody.setAttribute('aria-busy','false');}}}
 function drawHistory(data){
  historyBody.replaceChildren();const list=make('div',undefined,'account-request-list');
  for(const request of data.requests){
   const item=make('article',undefined,'account-request'+(request.error?' error':'')),heading=make('div',undefined,'account-request-title'),model=make('strong',request.model||'Chưa rõ model'),stamp=make('time',time(request.timestamp));heading.append(model,stamp);
   const source=make('div',undefined,'account-request-source');const sourcePrefix=request.thread_source==='subagent'?'Agent':request.thread_source==='desktop'?'Chat':request.thread_source==='exec'?'Exec':'Nguồn';const sourceName=String(request.thread_title||request.thread_parent_title||'Chưa rõ chat');if(request.thread_id&&/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(request.thread_id)){const link=make('a',sourcePrefix+' · '+sourceName);link.href='#s='+request.thread_id;link.title=request.thread_parent_title?'Qua '+request.thread_parent_title:sourceName;link.onclick=()=>{closeHistory();window.chatShell?.choose?.(request.thread_id);};source.append(link);}else source.append(make('span',sourcePrefix+' · '+sourceName));
   const status=request.error?[request.http_status,request.error_message||'Lỗi'].filter(Boolean).join(' · '):request.http_status||'Thành công',stats=make('p',number(request.total_tokens)+' token · '+number(Math.round(request.latency_ms||0))+' ms · '+status),details=make('details'),summary=make('summary','Chi tiết yêu cầu'),metrics=make('dl');details.append(summary,metrics);
   for(const[label,value]of [['Tài khoản',request.account_title||request.account||historyTarget.name],['Model',request.model||'Chưa rõ'],['Mức suy luận',request.effort||'Chưa rõ'],['Tốc độ ưu tiên',request.tier||'Chưa rõ'],['Token vào',number(request.input_tokens)],['Token ra',number(request.output_tokens)],['Token cache',number(request.cached_tokens)],['Tổng token',number(request.total_tokens)],['Độ trễ',number(request.latency_ms)+' ms'],['Trạng thái / lỗi',status],['Mã chat',request.thread_id||'Chưa rõ']])metrics.append(make('dt',label),make('dd',value));
   item.append(heading,source,stats,details);list.append(item);
  }
  if(!data.requests.length)list.append(make('p','Chưa có yêu cầu Codex trong khoảng này.'));historyBody.append(list);const pager=make('div',undefined,'pager');pager.append(make('span',data.request_total?number(data.offset+1)+'–'+number(data.offset+data.requests.length)+' / '+number(data.request_total):'0 yêu cầu'));
  for(const[label,offset,disabled]of[['← Trước',Math.max(0,data.offset-data.limit),data.offset===0],['Sau →',data.offset+data.limit,!data.has_more]]){const button=make('button',label);button.type='button';button.disabled=disabled;button.onclick=()=>loadHistory(offset);pager.append(button);}historyBody.append(pager);
 }
 function createEntry(card){
  const root=make(card?'article':'tr',undefined,card?'account-item':''),identity=make(card?'div':'td',undefined,'account-identity'),name=make('div',undefined,'account-name'),plan=make('div',undefined,'account-secondary'),stale=make('div','Dữ liệu hạn mức cũ','account-secondary slow');identity.append(name,plan,stale);root.append(identity);
  const tools=make('div',undefined,'account-tools'),history=make('button','Yêu cầu cuối','account-history-button'),details=make('details',undefined,'account-row-details'),summary=make('summary','Chi tiết'),detailText=make('p');history.type='button';history.onclick=()=>openHistory(root._account,history);details.append(summary,detailText);tools.append(history,details);identity.append(tools);
  const metrics={};
  for(const [key,label]of [['weekly','Tuần còn'],['hourly','5h còn']]){const cell=make(card?'div':'td',undefined,'account-'+key),caption=make('span',label,'account-field-label'),box=make('div',undefined,'account-quota'),value=make('span'),track=make('div',undefined,'quota-track'),fill=make('div',undefined,'quota-fill'),reset=make('span',undefined,'account-reset');track.append(fill);box.append(value,track);cell.append(caption,box,reset);root.append(cell);metrics[key]={cell,value,fill,reset};}
  const speed=make(card?'div':'td',undefined,'account-speed'),speedCaption=make('span','Tốc độ','account-field-label'),speedValue=make('span');speed.append(speedCaption,speedValue);root.append(speed);
  const auth=make(card?'div':'td',undefined,'account-auth'),authCaption=make('span','Đăng nhập','account-field-label'),pill=make('span',undefined,'auth-pill');auth.append(authCaption,pill);root.append(auth);
  const entry={root,name,plan,stale,metrics,speed,speedValue,pill,history,detailText,signature:''};entryObserver?.observe(root);return entry;
 }
 function updateEntry(entry,value){
  const signature=JSON.stringify(value);if(signature===entry.signature)return;entry.signature=signature;
  entry.root._account=value;attr(entry.root,'data-account-key',value.key);text(entry.name,value.name);attr(entry.name,'title',value.title);text(entry.plan,[value.workspace,value.plan].filter(Boolean).join(' · ')||'Tài khoản');hidden(entry.stale,!value.stale);entry.history.disabled=!value.historyKey;
  const latest=value.latestRequest,latestStatus=latest?(latest.error?[latest.http_status,latest.error_message||latest.error_category||'Lỗi'].filter(Boolean).join(' · '):latest.http_status||'Thành công'):'Chưa có yêu cầu';
  text(entry.history,latest?'Yêu cầu cuối · '+latestStatus:'Yêu cầu cuối · Chưa có');attr(entry.history,'aria-label','Yêu cầu cuối của '+value.name);attr(entry.history,'title',latest?'Yêu cầu cuối '+time(latest.timestamp)+(value.requestRecent?' · mới':' · cũ')+(latest.error?' · '+(latest.error_category||'lỗi'):''): 'Chưa có yêu cầu gần đây');
  text(entry.detailText,'Mã tài khoản: '+value.key+'\nKiểm tra đăng nhập: '+value.authTime+'\n'+(latest?'Yêu cầu cuối: '+latestStatus+' · '+time(latest.timestamp):'Chưa có yêu cầu')+'\n'+(value.converted?'Không có cửa sổ 5h; giá trị quy đổi từ tuần, không phải hạn mức vô hạn.':'Hạn mức chưa rõ không có nghĩa là không giới hạn.'));
  for(const key of ['weekly','hourly']){
   const field=entry.metrics[key],amount=value[key],hourly=key==='hourly';
   const converted=hourly&&value.converted;
   text(field.value,amount==null?'—':number(amount)+'%'+(converted?' quy đổi':''));
   // 100/7 percentage points of weekly allowance correspond to 100 of 5h.
   // The gradient stop is relative to the filled segment, not the full track.
   const usable=amount==null||value.weekly==null?null:Math.min(amount,value.weekly*7);
   const className='quota-fill'+(amount===0?' empty':'')+(hourly?' quota-hourly'+(value.weekly==null?' quota-unknown':'')+(converted?' quota-converted':''):'');
   if(field.fill.className!==className)field.fill.className=className;
   // An account without a 5h window can exceed 100% in equivalent units.
   // Its meter uses the 700% weekly-equivalent capacity, not a clipped 5h bar.
   for(const [name,width]of [['--quota',converted?(value.weekly??0):(amount??0)],['--usable-percent',amount>0&&usable!=null?100*usable/amount:0]])
    if(field.fill.style.getPropertyValue(name)!==String(width))field.fill.style.setProperty(name,String(width));
   const explanation=hourly&&amount!=null?(usable==null?' · Chưa có hạn mức tuần để quy đổi':
    ' · Quy đổi ước tính theo tỷ lệ 1% tuần = 7% 5h: '+number(usable)+'% xanh, '+number(Math.max(0,amount-usable))+'% vượt phần tuần còn lại'):'',
    title=(converted?'Không có cửa sổ 5h · '+(amount==null?'Chưa có hạn mức tuần để quy đổi':number(value.weekly)+'% tuần × 7 = '+number(amount)+'% 5h quy đổi')+' · Đặt lại tuần '+time(value.weeklyReset):'Đặt lại '+time(value[key+'Reset']))+explanation+(hourly&&value.weekly===0&&amount>0?' · chưa dùng được vì hết tuần':'');
   attr(field.cell,'title',title);attr(field.fill.parentNode,'aria-label',title);
  }
  text(entry.speedValue,value.speed==null?'—':number(value.speed)+' tok/s');const speedClass=value.speed!=null&&value.speed<15?'slow':'';if(entry.speedValue.className!==speedClass)entry.speedValue.className=speedClass;const speedReasons={ready:'Trung vị request thành công trong 5 phút · output gồm reasoning; không phải tốc độ chữ trực tiếp',no_recent_success:'Chưa có request thành công gần đây',recent_error:'Request gần nhất lỗi',quota_exhausted:'Tài khoản hết hạn mức',auth_error:'Tài khoản cần đăng nhập lại',insufficient_samples:'Chưa đủ mẫu request thành công'};attr(entry.speed,'title',speedReasons[value.speedState]||speedReasons.insufficient_samples);
  text(entry.pill,value.auth==='unknown'?'Chưa rõ':value.auth==='error'?'Cần đăng nhập':'Đã đăng nhập');const authClass='auth-pill'+(value.auth==='ok'?'':' '+value.auth);if(entry.pill.className!==authClass)entry.pill.className=authClass;attr(entry.pill,'title','Kiểm tra '+value.authTime);
  updateCountdown(entry,clockNow());
 }
 function order(parent,children){
  const wanted=new Set(children);for(const child of [...parent.children])if(!wanted.has(child))child.remove();
  children.forEach((child,index)=>{if(parent.children[index]===child)return;if(parent.moveBefore&&child.isConnected&&parent.isConnected)parent.moveBefore(child,parent.children[index]||null);else parent.insertBefore(child,parent.children[index]||null);});
 }
 function render(data,query=''){
  lastData=data;lastQuery=query;const search=String(query||'').trim().toLocaleLowerCase('vi'),now=Number.isFinite(data.now)?data.now:Date.now()/1000;if(clockBase!==now){clockBase=now;clockStart=performance.now();}
  const accounts=(data.accounts||[]).filter(a=>a.registered).map((a,index)=>projection(a,now,index));updateFilters(accounts);
  const selected=preferences.filters,values=accounts.filter(value=>{
   if(search&&![value.name,value.title,value.workspace,value.plan].join(' ').toLocaleLowerCase('vi').includes(search))return false;
   if(selected.account&&value.key!==selected.account)return false;
   for(const key of ['workspace','plan'])if(selected[key]&&selected[key]!== (value[key]?'value:'+value[key]:'missing'))return false;
   if(selected.auth&&selected.auth!==value.auth)return false;
   switch(selected.quota){case 'available':return value.hourly>0&&value.weekly>0;case 'hourly-empty':return value.hourly===0;case 'weekly-empty':return value.weekly===0;case 'unknown':return value.hourly==null||value.weekly==null;case 'stale':return value.stale;default:return true;}
  });text(resultCount,values.length===accounts.length?number(accounts.length)+' tài khoản':number(values.length)+' / '+number(accounts.length)+' tài khoản');
  const factor=preferences.direction==='asc'?1:-1;
  values.sort((a,b)=>{let compared=0;if(preferences.sort==='name')compared=collator.compare(a.name,b.name);else if(preferences.sort==='auth')compared=({error:0,unknown:1,ok:2}[a.auth]-{error:0,unknown:1,ok:2}[b.auth]);else{const left=a[preferences.sort],right=b[preferences.sort];if(left==null||right==null){if(left!==right)return left==null?1:-1;}else compared=preferences.sort.endsWith('Reset')?Math.max(0,left-now)-Math.max(0,right-now):left-right;}return factor*compared||collator.compare(a.name,b.name)||collator.compare(a.key,b.key);});
  const cache=preferences.view==='table'?rows:cards,parent=preferences.view==='table'?body:items,wanted=new Set(values.map(value=>value.key)),children=[];activeEntries=[];
  for(const value of values){let entry=cache.get(value.key);if(!entry){entry=createEntry(cache===cards);cache.set(value.key,entry);}updateEntry(entry,value);children.push(entry.root);activeEntries.push(entry);}order(parent,children);
  for(const cache of [rows,cards])for(const[key,entry]of cache)if(!wanted.has(key)){entryObserver?.unobserve(entry.root);entry.root.remove();cache.delete(key);}
  hidden(empty,values.length!==0);updateControls();scheduleCountdown();
 }
 updateControls();hidden(empty,true);
 window.monitorAccounts={render};
 window.renderAccounts=data=>render(data,document.getElementById('search')?.value||'');
})();
