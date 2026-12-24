/* Desktop conversation rail and mobile drawer. Preserve DOM and the active wheel target. */
(()=>{'use strict';
 const by=id=>document.getElementById(id),app=document.querySelector('.app-shell');
 const rail=by('app-sidebar'),content=document.querySelector('.app-content');
 const searchRegion=document.querySelector('.sidebar-filter');
 const turnNotice=document.createElement('section');turnNotice.className='shell-turn-notice';turnNotice.hidden=true;turnNotice.setAttribute('role','status');
 const turnNoticeTitle=document.createElement('strong'),turnNoticeReason=document.createElement('p'),turnNoticeCode=document.createElement('code');turnNotice.append(turnNoticeTitle,turnNoticeReason,turnNoticeCode);document.querySelector('.app-header').after(turnNotice);
 const rows=new Map(),headings=new Map(),firstSeen=new Map();
 const numberFormat=new Intl.NumberFormat('vi-VN',{maximumFractionDigits:1});
 const mobileQuery=matchMedia('(max-width:760px)');
 let data=null,control={threads:[],pending:[]},selection='',mounted='',sidebarRestore=null,selectedSession=null;
 let known=[],pendingIds=new Set(),emptyNode=null,viewportHeight=0,fullViewportHeight=window.innerHeight,viewportLayoutKey=Math.round(window.innerWidth)+':'+(window.screen?.orientation?.type||'');
 let viewportLayoutGeneration=0,viewportLayoutPending=false;
 let navigation=null;
 const mobile=()=>mobileQuery.matches;
 const setText=(node,value)=>{if(node.textContent!==value)node.textContent=value;};
 const setAttribute=(node,name,value)=>{if(node.getAttribute(name)!==value)node.setAttribute(name,value);};
 const setHidden=(node,value)=>{if(node.hidden!==value)node.hidden=value;};
 const setClass=(node,value)=>{if(node.className!==value)node.className=value;};
 const backdropStarts=new WeakSet();
 const outsideDialog=(event,dialog)=>{if(event.target!==dialog)return false;const box=dialog.getBoundingClientRect();return event.clientX<box.left||event.clientX>box.right||event.clientY<box.top||event.clientY>box.bottom;};
 const watchBackdrop=dialog=>{dialog.addEventListener('pointerdown',event=>{backdropStarts.delete(dialog);if(event.isPrimary!==false&&event.button===0&&outsideDialog(event,dialog))backdropStarts.add(dialog);});dialog.addEventListener('pointercancel',()=>backdropStarts.delete(dialog));dialog.addEventListener('close',()=>backdropStarts.delete(dialog));};
 const dialogBackdropClick=(event,dialog)=>{const started=backdropStarts.has(dialog);backdropStarts.delete(dialog);return started&&event.button===0&&outsideDialog(event,dialog);};
 function initializeBrand(){
  const name='Cockdex';
  const brand=document.querySelector('.sidebar-brand strong'),welcome=document.querySelector('.shell-welcome h2');
  if(brand)setText(brand,name);if(welcome)setText(welcome,name);
  setText(by('shell-chat-title'),name);
  for(const mark of document.querySelectorAll('.shell-mark')){
   const image=document.createElement('img');image.src='/monitor.png';image.alt='';image.width=32;image.height=32;
   image.decoding='async';mark.replaceChildren(image);
  }
 }
 function drawerOpen(){return app.classList.contains('sidebar-open');}
 function sidebar(open,focus=true){
  if(mobile()){
   const changed=drawerOpen()!==open;
   if(changed&&navigation&&!navigation.replaying){if(open){if(!navigation.openLayer('drawer'))return;}else navigation.closeLayer('drawer');}
   app.classList.toggle('sidebar-open',open);
   rail.inert=!open;content.inert=open;
   setAttribute(by('sidebar-open'),'aria-expanded',String(open));
   setAttribute(rail,'aria-hidden',String(!open));
   if(changed&&focus){if(open){sidebarRestore=document.activeElement;by('sidebar-close').focus({preventScroll:true});}
    else if(sidebarRestore?.isConnected)sidebarRestore.focus({preventScroll:true});}
  }else{
   app.classList.toggle('sidebar-collapsed',!open);rail.inert=!open;content.inert=false;
   setAttribute(rail,'aria-hidden',String(!open));
   setAttribute(by('sidebar-open'),'aria-expanded',String(open));
   try{localStorage.setItem('monitor-sidebar-collapsed',String(!open));}catch{}
  }
 }
 function closeMobileDrawer(){if(mobile()&&drawerOpen())sidebar(false);}
 const nativeAndroidVersion=(navigator.userAgent.match(/(?:Cockdex|CodexCockpit)Android\/(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)(?=\s|$)/)||[])[1]||'';
 const appVersion=nativeAndroidVersion||'';
 let updatesStarted=false,updatesBusy=false,updatesTimer,updatesState=null,updatesReturn=null,localAndroidUpdate=null,updateOrigins=[],reachableUpdateOrigins=new Set();
 const updatesButton=document.createElement('button');updatesButton.type='button';updatesButton.id='shell-settings';updatesButton.className='shell-icon shell-settings';
 updatesButton.title='Cài đặt';updatesButton.setAttribute('aria-label','Cài đặt');
 updatesButton.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9.7 3.5h4.6l.5 2.2 1.5.9 2.2-.7 2.3 4-1.7 1.5v1.8l1.7 1.5-2.3 4-2.2-.7-1.5.9-.5 2.2H9.7l-.5-2.2-1.5-.9-2.2.7-2.3-4 1.7-1.5v-1.8L3.2 9.9l2.3-4 2.2.7 1.5-.9.5-2.2Z"/><circle cx="12" cy="12" r="3.25"/></svg>';
 by('sidebar-close').before(updatesButton);
 const updatesDialog=document.createElement('dialog');updatesDialog.id='shell-settings-dialog';updatesDialog.className='shell-settings-dialog';updatesDialog.setAttribute('aria-labelledby','shell-settings-title');
 const updatesHead=document.createElement('div');updatesHead.className='settings-heading';
 const updatesTitle=document.createElement('h2');updatesTitle.id='shell-settings-title';updatesTitle.textContent='Cài đặt';
 const closeIcon='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18"/></svg>';
 const updatesClose=document.createElement('button');updatesClose.type='button';updatesClose.className='shell-icon';updatesClose.innerHTML=closeIcon;updatesClose.setAttribute('aria-label','Đóng cài đặt');updatesDialog.tabIndex=-1;
 updatesHead.append(updatesTitle,updatesClose);
 const updatesProduct=document.createElement('p');updatesProduct.className='settings-product';updatesProduct.textContent='Cockdex';
 const updatesVersion=document.createElement('p');updatesVersion.className='settings-version';
 const updatesStatus=document.createElement('p');updatesStatus.className='settings-status';updatesStatus.setAttribute('role','status');
 const updatesActions=document.createElement('div');updatesActions.className='settings-update-actions';
 const updatesCheck=document.createElement('button');updatesCheck.type='button';updatesCheck.className='settings-check';updatesCheck.textContent='Kiểm tra cập nhật';
 const updatesDownload=document.createElement('a');updatesDownload.className='settings-download';updatesDownload.target='_blank';updatesDownload.rel='noopener noreferrer';updatesDownload.hidden=true;
 if(nativeAndroidVersion)updatesDownload.removeAttribute('target');
 updatesActions.append(updatesCheck,updatesDownload);
 const updatesNote=document.createElement('p');updatesNote.className='settings-note';updatesNote.textContent='Khi có bản mới, tải bộ cài rồi cập nhật thủ công.';
 const manualUpdate=document.createElement('label');manualUpdate.className='settings-manual-update';manualUpdate.hidden=true;manualUpdate.textContent='URL tải từ PC đã ghép — sao chép vào trình duyệt ngoài:';
 const manualUpdateURL=document.createElement('input');manualUpdateURL.type='text';manualUpdateURL.readOnly=true;manualUpdateURL.setAttribute('aria-label','URL tải APK từ PC');manualUpdateURL.onclick=()=>manualUpdateURL.select();
 const manualCopy=document.createElement('button');manualCopy.type='button';manualCopy.textContent='Sao chép URL';manualCopy.onclick=async()=>{manualUpdateURL.select();try{if(!navigator.clipboard?.writeText)throw new Error();await navigator.clipboard.writeText(manualUpdateURL.value);manualCopy.textContent='Đã sao chép';}catch{manualCopy.textContent='Chọn URL rồi sao chép';}};manualUpdate.append(manualUpdateURL,manualCopy);
 updatesDialog.append(updatesHead,updatesProduct,updatesVersion,updatesStatus,updatesActions,updatesNote,manualUpdate);document.body.append(updatesDialog);
 const androidPlatform=/Android/i.test(navigator.userAgent);
 const pairingButton=by('shell-phone'),pairingCount=document.createElement('span');
 const pairingLabel=document.createElement('span');pairingLabel.textContent='Ghép điện thoại';
 pairingCount.className='shell-pair-count';pairingCount.hidden=true;pairingCount.setAttribute('aria-hidden','true');
 pairingButton.replaceChildren(pairingLabel,pairingCount);
 const infoBody=document.createElement('dl');infoBody.className='shell-thread-information';const statusButton=by('shell-chat-info');statusButton.className='shell-status-button';statusButton.innerHTML='<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><circle cx="5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="19" cy="12" r="1.7"/></svg>';statusButton.setAttribute('aria-label','Trạng thái hội thoại');statusButton.title='Trạng thái hội thoại';statusButton.setAttribute('aria-haspopup','dialog');statusButton.setAttribute('aria-controls','shell-agents-dialog');
 const chatSearchHost=document.createElement('div');chatSearchHost.className='shell-chat-search-host';document.querySelector('.app-header').after(chatSearchHost);
 const chatSearch=window.CockdexChatSearch?.mount({host:chatSearchHost,toggleHost:statusButton.parentElement,getThreadId:()=>activePage==='tasks'?selection:'',request:(path,parameters,signal)=>api(path,parameters,signal),onJump:args=>{if(args.thread_id!==selection||activePage!=='tasks')throw new Error('Chat đã thay đổi.');if(typeof window.jumpToChatSearchResult!=='function')throw new Error('Chưa tải được bộ mở ngữ cảnh tìm kiếm.');return window.jumpToChatSearchResult(args);},onError:()=>{}});
 const searchButton=statusButton.parentElement.querySelector('.chat-search-toggle');
 if(searchButton)statusButton.before(searchButton);
 const jumpBottom=document.createElement('button');jumpBottom.type='button';jumpBottom.className='shell-jump-bottom';jumpBottom.hidden=true;jumpBottom.setAttribute('aria-label','Đến cuối hội thoại');jumpBottom.title='Đến cuối hội thoại';jumpBottom.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v16M5 13l7 7 7-7"/></svg>';content.append(jumpBottom);
 let jumpFrame=0;
 function jumpScrollport(){if((activePage!=='tasks'&&!overviewIsSplit())||!selection)return null;return window.monitorControl?.owns(selection)?by('controlled-detail')?.querySelector('.control-timeline'):by('detail')?.querySelector('.detail-scroll');}
 function updateJumpBottom(){jumpFrame=0;const scroll=jumpScrollport(),away=scroll&&!content.querySelector('.command-palette:not([hidden])')&&scroll.clientHeight>0&&(scroll.scrollHeight-scroll.clientHeight-scroll.scrollTop>70||scroll.querySelector('.control-search-context'));setHidden(jumpBottom,!away);if(!away)return;const host=content.getBoundingClientRect(),rect=scroll.getBoundingClientRect();const composer=[...content.querySelectorAll('.control-composer')].map(el=>el.getBoundingClientRect()).find(rect=>rect.width&&rect.height);
 const anchor=composer?.width?composer:rect;
 jumpBottom.style.left=(anchor.left+anchor.width/2-host.left)+'px';
 jumpBottom.style.top=Math.max(8,(composer?.width?composer.top:rect.bottom)-host.top-48)+'px';}
 function scheduleJumpBottom(){if(!jumpFrame)jumpFrame=requestAnimationFrame(updateJumpBottom);}
 jumpBottom.onclick=()=>{let scroll=jumpScrollport();if(!scroll)return;scroll.querySelector('.control-search-return')?.click();scroll=jumpScrollport();if(!scroll)return;scroll._readingHistory=false;scroll.scrollTop=scroll.scrollHeight;scheduleJumpBottom();};
 content.addEventListener('scroll',scheduleJumpBottom,{capture:true,passive:true});window.addEventListener('resize',scheduleJumpBottom);window.visualViewport?.addEventListener('resize',scheduleJumpBottom);
 const jumpChanges=new MutationObserver(scheduleJumpBottom);jumpChanges.observe(content,{childList:true,subtree:true,attributes:true,attributeFilter:['hidden']});
 window.addEventListener('pagehide',()=>{jumpChanges.disconnect();composerObserver?.disconnect();if(jumpFrame)cancelAnimationFrame(jumpFrame);jumpFrame=0;},{once:true});
 function syncChatSearch(){const id=activePage==='tasks'?selection:'';chatSearch?.select(id);chatSearch?.setEnabled(validAgentId(id)&&window.monitorControl?.isAuthenticated?.()===true);}
 chatSearch?.setEnabled(false);window.addEventListener('monitor-auth-state',syncChatSearch);
 const agentMetadata=new Map(),agentCache=new Map(),agentRows=new Map();
 let toolsWindow='',agentThread='',agentState=null,agentBusy=false,agentError='',agentTimer,agentAbort,agentGeneration=0;
 const agentButton=document.createElement('button');agentButton.type='button';
 const agentDialog=document.createElement('dialog');agentDialog.id='shell-agents-dialog';agentDialog.className='shell-settings-dialog shell-agents-dialog';agentDialog.setAttribute('aria-labelledby','shell-agents-title');
 const agentHead=document.createElement('div');agentHead.className='settings-heading';
 const agentTitle=document.createElement('h2');agentTitle.id='shell-agents-title';agentTitle.textContent='Trạng thái hội thoại';
 const agentClose=document.createElement('button');agentClose.type='button';agentClose.className='shell-icon';agentClose.innerHTML=closeIcon;agentClose.setAttribute('aria-label','Đóng trạng thái hội thoại');agentDialog.tabIndex=-1;agentHead.append(agentTitle,agentClose);
 const agentStatus=document.createElement('p');agentStatus.className='settings-note';agentStatus.setAttribute('role','status');
 const agentList=document.createElement('div');agentList.className='shell-agent-list';
 const agentRetry=document.createElement('button');agentRetry.type='button';agentRetry.className='settings-check';agentRetry.textContent='Làm mới';
 const actionTabs=document.createElement('div');actionTabs.className='shell-action-tabs';actionTabs.setAttribute('role','tablist');actionTabs.setAttribute('aria-label','Công cụ hội thoại');
 const agentPanel=document.createElement('section');agentPanel.id='shell-agent-panel';agentPanel.setAttribute('role','tabpanel');agentPanel.append(agentStatus,agentList,agentRetry);
 const timerPanel=document.createElement('section');timerPanel.id='shell-timer-panel';timerPanel.setAttribute('role','tabpanel');
 const requestPanel=document.createElement('section');requestPanel.id='shell-request-panel';requestPanel.setAttribute('role','tabpanel');
 const infoPanel=document.createElement('section');infoPanel.id='shell-info-panel';infoPanel.setAttribute('role','tabpanel');
 const infoAgentActions=document.createElement('div');infoAgentActions.className='shell-agent-info-actions';infoAgentActions.hidden=true;
 const infoAgentStop=document.createElement('button');infoAgentStop.type='button';infoAgentStop.textContent='Yêu cầu dừng agent';infoAgentStop.title='Gửi yêu cầu qua chat cha để dùng công cụ phối hợp; chưa xác nhận agent đã dừng.';
 const infoAgentStopNotice=document.createElement('p');infoAgentStopNotice.className='settings-note';infoAgentStopNotice.setAttribute('role','status');infoAgentActions.append(infoAgentStop,infoAgentStopNotice);infoPanel.append(infoBody,infoAgentActions);
 infoAgentStop.onclick=async()=>{const id=selection,state=window.monitorControl?.agentStopState?.();if(state?.thread_id!==id||!state.available||state.disabled)return;const pending=window.monitorControl.requestAgentStop();renderThreadInfo();try{await pending;}finally{if(selection===id)renderThreadInfo();}};
 const toolButtons={},toolTabs={},toolPanels={info:infoPanel,agents:agentPanel,timers:timerPanel,requests:requestPanel};let actionTab='info',actionReturn=statusButton;
 for(const [key,label]of [['info','Thông tin'],['agents','Agent'],['timers','Hẹn giờ'],['requests','Yêu cầu']]){
  const tab=key==='agents'?agentButton:document.createElement('button');tab.type='button';tab.id='shell-action-tab-'+key;tab.textContent=label;tab.setAttribute('role','tab');tab.setAttribute('aria-controls',toolPanels[key].id);toolPanels[key].setAttribute('aria-labelledby',tab.id);tab.onclick=()=>selectActionTab(key);actionTabs.append(tab);toolTabs[key]=toolButtons[key]=tab;
 }
 agentDialog.append(agentHead,actionTabs,infoPanel,agentPanel,timerPanel,requestPanel);document.body.append(agentDialog);watchBackdrop(agentDialog);watchBackdrop(updatesDialog);
 const timerStatus=document.createElement('p');timerStatus.className='settings-note';timerStatus.setAttribute('role','status');const timerList=document.createElement('div');timerList.className='shell-timer-list';const timerRetry=document.createElement('button');timerRetry.type='button';timerRetry.className='settings-check';timerRetry.textContent='Làm mới';timerPanel.append(timerStatus,timerList,timerRetry);
 const requestStatus=document.createElement('p');requestStatus.className='settings-note';requestStatus.setAttribute('role','status');const requestBody=document.createElement('div');requestBody.className='shell-request-history';const requestRetry=document.createElement('button');requestRetry.type='button';requestRetry.className='settings-check';requestRetry.textContent='Làm mới';requestPanel.append(requestStatus,requestBody,requestRetry);
 let timerState=null,timerBusy=false,timerError='',timerGeneration=0,timerAbort,requestData=null,requestBusy=false,requestError='',requestGeneration=0,requestAbort;const requestView={id:'',data:null,offset:0,signature:''};requestView.onRequestStart=()=>{requestBusy=true;requestError='';renderThreadTools();};requestView.onRequestDone=data=>{requestData=data;requestBusy=false;renderThreadTools();};requestView.onRequestError=error=>{requestError=error.message;requestBusy=false;renderThreadTools();};
 function selectActionTab(key){actionTab=key;if(key!=='agents')stopAgentPolling();for(const name of Object.keys(toolTabs)){setHidden(toolPanels[name],name!==key);setAttribute(toolTabs[name],'aria-selected',String(name===key));toolTabs[name].tabIndex=name===key?0:-1;}setText(agentTitle,'Trạng thái hội thoại');if(key==='info')renderThreadInfo();if(key==='agents'&&!agentBusy)loadAgents();if(key==='timers'&&!timerBusy&&!timerState)loadTimers();if(key==='requests'&&!requestBusy&&!requestData)loadThreadRequests();}
 actionTabs.onkeydown=event=>{const keys=Object.keys(toolTabs),at=keys.indexOf(actionTab);let next;if(event.key==='ArrowRight')next=keys[(at+1)%keys.length];else if(event.key==='ArrowLeft')next=keys[(at+keys.length-1)%keys.length];else if(event.key==='Home')next=keys[0];else if(event.key==='End')next=keys.at(-1);else return;event.preventDefault();selectActionTab(next);toolTabs[next].focus();};
 function renderThreadTools(){
  const visible=(activePage==='tasks'||overviewIsSplit())&&validAgentId(selection);setHidden(statusButton,!visible);setAttribute(statusButton,'aria-expanded',String(agentDialog.open));
  setText(toolButtons.timers,'Hẹn giờ'+(timerState?' '+timerState.timers.length:timerBusy?'…':''));
  const count=requestData?.request_total??currentSession()?.requests;setText(toolButtons.requests,'Yêu cầu'+(Number.isFinite(count)?' '+numberFormat.format(count):''));
  setText(timerStatus,timerError?'Chưa tải được lịch. '+timerError:timerBusy&&!timerState?'Đang tải lịch…':timerState?.timers.length?(timerState.incomplete?'Lịch của hội thoại này · chỉ xem. Một số lịch chưa đọc được.':'Lịch của hội thoại này · chỉ xem.'):timerState?'Chưa có lịch trong hội thoại này.':'Đang tải lịch…');
  setAttribute(timerList,'aria-busy',String(timerBusy));timerRetry.disabled=timerBusy;
  timerList.replaceChildren();for(const timer of timerState?.timers||[]){const row=document.createElement('article');row.className='shell-timer-row';const name=document.createElement('strong'),schedule=document.createElement('span'),status=document.createElement('small');name.textContent=timer.name||'Lịch nhắc';schedule.textContent=timer.schedule_label||'';status.textContent=[timer.status_label,typeof timer.next_due_at==='number'?'Dự kiến: '+new Date(timer.next_due_at*1000).toLocaleString('vi-VN'):null].filter(Boolean).join(' · ');row.append(name,schedule,status);timerList.append(row);}
  setText(requestStatus,requestError?'Chưa tải được yêu cầu. '+requestError:requestBusy&&!requestData?'Đang tải yêu cầu Codex…':requestData?'Lịch sử yêu cầu của hội thoại.':'Đang tải yêu cầu Codex…');requestRetry.disabled=requestBusy;setAttribute(requestBody,'aria-busy',String(requestBusy));
 }
 async function loadTimers(){
  if(!agentThread||timerBusy)return;const id=agentThread,generation=timerGeneration,abort=new AbortController();timerAbort=abort;timerBusy=true;timerError='';renderThreadTools();const timeout=setTimeout(()=>abort.abort(),6000);
  try{const response=await fetch('/api/control/thread-timers?thread_id='+encodeURIComponent(id),{credentials:'same-origin',cache:'no-store',signal:abort.signal});if(!response.ok)throw new Error(response.status===401?'Cần kết nối thiết bị.':'Máy tính chưa trả lời.');const state=await response.json();if(state.thread_id!==id||!Array.isArray(state.timers)||state.read_only!==true)throw new Error('Dữ liệu lịch chưa hợp lệ.');if(generation===timerGeneration&&id===agentThread)timerState={...state,timers:state.timers.filter(row=>row&&typeof row.name==='string').slice(0,256)};
  }catch(error){if(generation===timerGeneration&&id===agentThread)timerError=error.name==='AbortError'?'Phản hồi quá lâu.':error.message;}finally{clearTimeout(timeout);if(generation===timerGeneration&&id===agentThread){timerBusy=false;timerAbort=null;renderThreadTools();}}
 }
 function showRequestData(data){requestData={requests:data.requests||[],offset:data.offset||0,limit:data.limit||50,request_total:data.request_total??currentSession()?.requests??0,has_more:data.has_more===true};requestView.id=agentThread;requestView.data={session:data.session||currentSession()};if(typeof renderRequests==='function')renderRequests(requestData,requestBody,requestView);renderThreadTools();}
 async function loadThreadRequests(){
  if(!agentThread||requestBusy)return;const id=agentThread,generation=requestGeneration,abort=new AbortController();requestAbort=abort;requestBusy=true;requestError='';renderThreadTools();
  try{const p=params();p.set('id',id);p.set('offset',String(requestView.offset||0));const data=await api('/api/requests',p,abort.signal);if(!Array.isArray(data.requests))throw new Error('Dữ liệu yêu cầu chưa hợp lệ.');if(generation===requestGeneration&&id===agentThread)showRequestData(data);
  }catch(error){if(generation===requestGeneration&&id===agentThread)requestError=error.name==='AbortError'?'Phản hồi quá lâu.':error.message;}finally{if(generation===requestGeneration&&id===agentThread){requestBusy=false;requestAbort=null;renderThreadTools();}}
 }
 function requestDetail(data){if(data.session?.id!==selection)return true;const signature=JSON.stringify([data.requests,data.offset,data.limit,data.request_total,data.has_more,data.session?.tokens,data.session?.errors]);if(!requestBusy&&(!requestData||!requestView.offset)&&requestBody.dataset.signature!==signature){requestBody.dataset.signature=signature;showRequestData(data);}else renderThreadTools();return true;}
 timerRetry.onclick=()=>loadTimers();requestRetry.onclick=()=>loadThreadRequests();

 const agentContext=document.createElement('div');agentContext.className='shell-agent-context';agentContext.hidden=true;
 const agentParent=document.createElement('button');agentParent.type='button';agentParent.textContent='← Phiên cha';
 const agentContextText=document.createElement('span');agentContext.append(agentParent,agentContextText);document.querySelector('.app-header').after(agentContext);
 const validAgentId=value=>typeof value==='string'&&/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(value);
 const agentPreferencesKey='cockdex-agent-view-options',agentPreferences={view:'list',density:'normal',sort:'name',direction:'asc',status:'',search:''};
 const agentStatusValues=['','running','idle','done','waiting','error','stopped','closed','disconnected','unknown'];
 try{const saved=JSON.parse(localStorage.getItem(agentPreferencesKey)||'{}');for(const[key,allowed]of Object.entries({view:['list','cards'],density:['compact','normal','relaxed'],sort:['name','status'],direction:['asc','desc'],status:agentStatusValues}))if(allowed.includes(saved?.[key]))agentPreferences[key]=saved[key];if(typeof saved?.search==='string'&&saved.search.length<=300)agentPreferences.search=saved.search;}catch{}
 const agentControls=document.createElement('div');agentControls.className='shell-agent-options';agentPanel.prepend(agentControls);
 const agentResultCount=document.createElement('span');agentResultCount.setAttribute('role','status');
 function agentOption(label,key,choices){const wrapper=document.createElement('label'),caption=document.createElement('span'),select=document.createElement('select');caption.textContent=label;select.id='agent-option-'+key;select.setAttribute('aria-label',label);for(const[value,text]of choices){const option=document.createElement('option');option.value=value;option.textContent=text;select.append(option);}select.value=agentPreferences[key];select.onchange=()=>changeAgentOption(key,select.value);wrapper.append(caption,select);return{wrapper,select,key};}
 const agentView=agentOption('Hiển thị','view',[['list','Danh sách'],['cards','Thẻ']]),agentSort=agentOption('Sắp xếp','sort',[['name','Tên agent'],['status','Trạng thái']]),agentDensity=agentOption('Mật độ','density',[['compact','Gọn'],['normal','Vừa'],['relaxed','Thoáng']]);
 const agentDirection=document.createElement('button');agentDirection.type='button';agentDirection.id='agent-option-direction';agentDirection.onclick=()=>changeAgentOption('direction',agentPreferences.direction==='asc'?'desc':'asc');
 const agentFilter=agentOption('Trạng thái','status',[['','Mọi trạng thái'],['running','Đang chạy'],['idle','Chờ tin nhắn'],['done','Hoàn thành'],['waiting','Cần xử lý'],['error','Lỗi'],['stopped','Đã dừng'],['closed','Đã đóng'],['disconnected','Mất kết nối'],['unknown','Chưa rõ']]);
 const agentSearchLabel=document.createElement('label'),agentSearchCaption=document.createElement('span'),agentSearch=document.createElement('input');agentSearchCaption.textContent='Tìm agent';agentSearch.type='search';agentSearch.id='agent-option-search';agentSearch.maxLength=300;agentSearch.value=agentPreferences.search;agentSearch.placeholder='Tên, đường dẫn hoặc vai trò';agentSearch.setAttribute('aria-label','Tìm agent');agentSearch.oninput=()=>changeAgentOption('search',agentSearch.value);agentSearchLabel.append(agentSearchCaption,agentSearch);
 const agentClear=document.createElement('button');agentClear.type='button';agentClear.textContent='Xóa bộ lọc';agentClear.onclick=()=>{agentPreferences.status='';agentPreferences.search='';saveAgentOptions();renderAgents();};
 const agentPanelSort=agentOption('Sắp xếp','sort',[['name','Tên agent'],['status','Trạng thái']]),agentPanelDirection=agentOption('Thứ tự','direction',[['asc','Tăng dần'],['desc','Giảm dần']]);agentPanelSort.select.id='agent-panel-sort';agentPanelDirection.select.id='agent-panel-direction';
 const agentViewOptions=window.createViewOptions?.({host:agentControls,title:'Hiển thị và bộ lọc agent',view:agentView.wrapper,sort:agentSort.wrapper,direction:agentDirection,density:agentDensity.wrapper,filters:[agentPanelSort.wrapper,agentPanelDirection.wrapper,agentSearchLabel,agentFilter.wrapper,agentClear],count:agentResultCount,parentLayer:'agents'});
 function saveAgentOptions(){try{localStorage.setItem(agentPreferencesKey,JSON.stringify(agentPreferences));}catch{}}
 function changeAgentOption(key,value){if(agentPreferences[key]===value)return;agentPreferences[key]=value;saveAgentOptions();renderAgents();}
 function agentStatusGroup(row){return({completed:'done',errored:'error',pending_init:'running',loading:'running',shutdown:'closed',archived:'closed',not_found:'unknown'})[row.status]|| (agentStatusValues.includes(row.status)?row.status:'unknown');}
 function orderedAgentRows(){
  const all=agentState?.agents||[],byId=new Map(all.map(row=>[row.id,row])),query=agentPreferences.search.trim().toLocaleLowerCase('vi'),matches=new Set(all.filter(row=>(!agentPreferences.status||agentStatusGroup(row)===agentPreferences.status)&&(!query||[agentLabel(row),row.role].filter(Boolean).join(' ').toLocaleLowerCase('vi').includes(query))).map(row=>row.id)),included=new Set(matches);
  for(const id of matches){let parent=byId.get(id)?.parent_id;const seen=new Set([id]);while(byId.has(parent)&&!seen.has(parent)){seen.add(parent);included.add(parent);parent=byId.get(parent).parent_id;}}
  const groups=new Map();for(const row of all){const key=byId.has(row.parent_id)?row.parent_id:'';if(!groups.has(key))groups.set(key,[]);groups.get(key).push(row);}
  const compare=(a,b)=>{const field=row=>agentPreferences.sort==='status'?(agentLabels[row.status]||agentLabels.unknown):agentLabel(row);const result=field(a).localeCompare(field(b),'vi',{numeric:true,sensitivity:'base'})||agentLabel(a).localeCompare(agentLabel(b),'vi',{numeric:true,sensitivity:'base'})||a.id.localeCompare(b.id);return agentPreferences.direction==='asc'?result:-result;};
  for(const rows of groups.values())rows.sort(compare);const rows=[],seen=new Set();const visit=row=>{if(seen.has(row.id))return;seen.add(row.id);if(included.has(row.id))rows.push(row);for(const child of groups.get(row.id)||[])visit(child);};for(const root of groups.get('')||[])visit(root);for(const row of [...all].sort(compare))visit(row);
  return{rows,matches,total:all.length};
 }
 const agentLabels={running:'Đang chạy',idle:'Chờ tin nhắn',loading:'Đang tải',disconnected:'Mất kết nối',waiting:'Cần xử lý',done:'Hoàn thành',completed:'Hoàn thành',stopped:'Đã dừng',errored:'Lỗi',error:'Lỗi',closed:'Đã đóng',shutdown:'Đã đóng',archived:'Đã lưu trữ',unknown:'Chưa rõ trạng thái',pending_init:'Đang khởi tạo',not_found:'Không tìm thấy'};
 function agentLabel(row){const native=Object.hasOwn(row,'native_name'),name=native?row.native_name:row.name||row.title;return typeof name==='string'&&name.trim()&&!/^\/root(?:\/|$)/.test(name.trim())&&(native||name.trim()!==String(row.agent_path||'').split('/').at(-1))?name.trim().slice(0,400):'Agent';}
 function rememberAgent(row){agentMetadata.set(row.id,{...agentMetadata.get(row.id),...row,title:agentLabel(row)});while(agentMetadata.size>256)agentMetadata.delete(agentMetadata.keys().next().value);}
 function currentSession(){const metadata=agentMetadata.get(selection);return known.find(row=>row.id===selection)||(metadata?{...selectedSession,...metadata}:selectedSession);}
 function renderAgents(){
  const visible=(activePage==='tasks'||overviewIsSplit())&&validAgentId(selection);
  setHidden(agentButton,!visible);setText(agentButton,'Agent'+(agentState?' '+agentState.agents.length:agentBusy?'…':''));setAttribute(agentButton,'aria-label','Agent'+(agentState?' · '+agentState.agents.length+' phiên phụ':''));renderThreadTools();
  const session=currentSession(),child=[agentMetadata.get(selection),selectedSession?.id===selection?selectedSession:null,session].find(row=>row?.id===selection&&validAgentId(row.parent_id)&&row.parent_id!==selection),parent=agentState?.parent||(child?{id:child.parent_id,title:agentMetadata.get(child.parent_id)?.title||known.find(row=>row.id===child.parent_id)?.title}:null);
  setHidden(agentContext,!visible||!validAgentId(parent?.id));agentParent.onclick=()=>{if(validAgentId(parent?.id))choose(parent.id);};setAttribute(agentParent,'title',parent?.title||'Về phiên cha');
  setText(agentContextText,child?agentLabel(child)+' · '+(agentLabels[child.status]||agentLabels.unknown):'Phiên agent');
  setText(agentStatus,agentError?'Chưa tải được danh sách agent. '+agentError:agentBusy&&!agentState?'Đang tải agent…':agentState?.agents.length?(agentState.truncated?'Đang hiển thị một phần danh sách agent.':'Chọn agent để mở hội thoại.'):agentState?'Chưa có agent trong phiên này.':'Đang tải agent…');agentStatus.classList.toggle('is-error',!!agentError);
  setHidden(agentRetry,false);agentRetry.disabled=agentBusy;setAttribute(agentList,'aria-busy',String(agentBusy));
  const ordered=orderedAgentRows();for(const control of [agentView,agentSort,agentDensity,agentFilter,agentPanelSort,agentPanelDirection]){const key=control.key;if(control.select.value!==agentPreferences[key])control.select.value=agentPreferences[key];}if(agentSearch.value!==agentPreferences.search)agentSearch.value=agentPreferences.search;
  setAttribute(agentList,'data-agent-view',agentPreferences.view);setAttribute(agentList,'data-agent-density',agentPreferences.density);setText(agentDirection,agentPreferences.direction==='asc'?'↑':'↓');setAttribute(agentDirection,'aria-label',agentPreferences.direction==='asc'?'Tăng dần':'Giảm dần');setAttribute(agentDirection,'title',agentDirection.getAttribute('aria-label'));const clearDisabled=!agentPreferences.status&&!agentPreferences.search;if(agentClear.disabled!==clearDisabled)agentClear.disabled=clearDisabled;agentViewOptions?.setFilterCount(Number(!!agentPreferences.status)+Number(!!agentPreferences.search));setText(agentResultCount,ordered.matches.size===ordered.total?String(ordered.total):ordered.matches.size+' / '+ordered.total);setAttribute(agentResultCount,'title','Agent khớp bộ lọc / tổng số; các phiên cha cần thiết được giữ làm ngữ cảnh.');
  const wanted=new Set((agentState?.agents||[]).map(row=>row.id));for(const [index,row]of ordered.rows.entries()){
   let item=agentRows.get(row.id);
   if(!item){item=document.createElement('button');item.type='button';item.className='shell-agent-row';item.dataset.agent=row.id;const name=document.createElement('strong'),status=document.createElement('span'),path=document.createElement('small');item.append(name,status,path);agentRows.set(row.id,item);}
   item.onclick=()=>{rememberAgent(row);choose(row.id);if(agentDialog.open)closeAgents();};if(item.classList.contains('is-filter-context')===ordered.matches.has(row.id))item.classList.toggle('is-filter-context',!ordered.matches.has(row.id));if(agentList.children[index]!==item){if(agentList.moveBefore&&item.isConnected)agentList.moveBefore(item,agentList.children[index]||null);else agentList.insertBefore(item,agentList.children[index]||null);}
   setText(item.children[0],agentLabel(row));setText(item.children[1],agentLabels[row.status]||agentLabels.unknown);setText(item.children[2],row.role||'');setHidden(item.children[2],!row.role);setAttribute(item,'title',agentLabel(row));const depth=String(Math.max(0,Math.min(7,(Number(row.depth)||1)-1)));if(item.style.getPropertyValue('--agent-depth')!==depth)item.style.setProperty('--agent-depth',depth);
  }
  const shown=new Set(ordered.rows.map(row=>row.id));for(const[id,item]of agentRows){if(!shown.has(id))item.remove();if(!wanted.has(id))agentRows.delete(id);}if(agentState?.agents.length&&!ordered.matches.size)setText(agentStatus,'Không có agent khớp bộ lọc.');
 }
 function syncAgents(){
  const id=(activePage==='tasks'||overviewIsSplit())&&validAgentId(selection)?selection:'';
  if(id===agentThread&&toolsWindow===settings.window)return;toolsWindow=settings.window;
  stopAgentPolling();timerGeneration++;requestGeneration++;requestView.requestToken=requestGeneration;timerAbort?.abort();requestAbort?.abort();timerState=null;timerBusy=false;timerError='';requestData=null;requestBusy=false;requestError='';requestBody.replaceChildren();requestView.offset=0;agentThread=id;agentError='';agentState=agentCache.get(id)||null;renderAgents();
  if(agentPanelVisible())loadAgents();
 }
 function agentPanelVisible(){return agentDialog.open&&actionTab==='agents'&&!agentPanel.hidden&&!document.hidden&&!!agentThread&&agentThread===selection&&(activePage==='tasks'||overviewIsSplit());}
 function stopAgentPolling(){clearTimeout(agentTimer);agentTimer=null;agentGeneration++;const abort=agentAbort;agentAbort=null;agentBusy=false;abort?.abort();}
 async function loadAgents(){
  if(!agentPanelVisible()||agentBusy)return;
  clearTimeout(agentTimer);agentTimer=null;const id=agentThread,generation=agentGeneration,abort=new AbortController();agentAbort=abort;agentBusy=true;agentError='';renderAgents();const timeout=setTimeout(()=>abort.abort(),4500);
  try{
   const response=await fetch('/api/control/agents?thread_id='+encodeURIComponent(id),{credentials:'same-origin',cache:'no-store',signal:abort.signal});
   if(!response.ok)throw new Error(response.status===401?'Cần kết nối thiết bị.':'Máy tính chưa trả lời.');
   const state=await response.json();if(state.thread_id!==id||!Array.isArray(state.agents))throw new Error('Dữ liệu agent chưa hợp lệ.');
   if(generation!==agentGeneration||id!==agentThread||abort.signal.aborted||!agentPanelVisible())return;
   const rows=state.agents.filter(row=>row&&validAgentId(row.id)&&validAgentId(row.parent_id)&&row.id!==id).slice(0,256);
   agentState={thread_id:id,agents:rows,parent:validAgentId(state.parent?.id)?state.parent:null,truncated:state.truncated===true||state.agents.length>256};
   for(const row of rows)rememberAgent(row);if(agentState.parent)rememberAgent({...agentState.parent,name:agentState.parent.title});
   agentCache.set(id,agentState);while(agentCache.size>24)agentCache.delete(agentCache.keys().next().value);
  }catch(error){if(generation===agentGeneration&&id===agentThread&&agentPanelVisible())agentError=error.name==='AbortError'?'Phản hồi quá lâu.':error.message;}
  finally{clearTimeout(timeout);if(generation===agentGeneration&&id===agentThread){agentBusy=false;agentAbort=null;renderAgents();if(agentPanelVisible())agentTimer=setTimeout(loadAgents,5000);}}
 }
 function openThreadTools(key){if(navigation?.defer(()=>openThreadTools(key)))return;if(navigation&&!navigation.openLayer('agents'))return;actionReturn=statusButton;if(!agentDialog.open){if(agentDialog.showModal)agentDialog.showModal();else agentDialog.setAttribute('open','');}selectActionTab(key);renderAgents();if(key==='agents'&&!agentBusy)loadAgents();agentDialog.focus({preventScroll:true});}
 statusButton.onclick=()=>openThreadTools('info');
 function closeAgents(){stopAgentPolling();if(agentDialog.close)agentDialog.close();else agentDialog.removeAttribute('open');navigation?.closeLayer('agents');setAttribute(statusButton,'aria-expanded','false');actionReturn.focus({preventScroll:true});}
 agentClose.onclick=closeAgents;agentRetry.onclick=loadAgents;agentDialog.addEventListener('cancel',event=>{event.preventDefault();closeAgents();});agentDialog.addEventListener('close',()=>{stopAgentPolling();navigation?.closeLayer('agents');setAttribute(statusButton,'aria-expanded','false');});agentDialog.addEventListener('click',event=>{if(dialogBackdropClick(event,agentDialog))closeAgents();});
 document.addEventListener('visibilitychange',()=>{if(document.hidden)stopAgentPolling();else if(agentPanelVisible())loadAgents();});
 const unpair=document.createElement('button');unpair.type='button';unpair.className='settings-check settings-unpair';unpair.textContent='Hủy ghép nối với PC';unpair.hidden=true;
 const unpairStatus=document.createElement('p');unpairStatus.className='settings-note';unpairStatus.setAttribute('role','status');
 if(androidPlatform)updatesDialog.append(unpair,unpairStatus);
 unpair.onclick=async()=>{
  unpair.disabled=true;
  try{await window.monitorControl.unpair();location.reload();}
  catch(error){setText(unpairStatus,error.message||'Chưa hủy được ghép nối.');unpair.disabled=false;}
 };
 const nativeNotifications=navigator.userAgent.match(/\b(Cockdex|CodexCockpit)Notifications\/1\b/);
 const notificationSection=document.createElement('section');notificationSection.className='settings-pet settings-notifications';
 const notificationTitle=document.createElement('h3');notificationTitle.id='settings-notifications-title';notificationTitle.textContent='Thông báo';
 notificationSection.setAttribute('role','group');notificationSection.setAttribute('aria-labelledby',notificationTitle.id);
 const notificationStatus=document.createElement('p');notificationStatus.id='settings-notifications-status';notificationStatus.className='settings-note';notificationStatus.setAttribute('role','status');
 const notificationToggles=new Map();
 notificationSection.append(notificationTitle);
 for(const [key,text]of [['questions','Câu hỏi và yêu cầu duyệt'],['completions','Hoàn thành tác vụ']]){
  const label=document.createElement('label');label.className='settings-pet-toggle';
  const caption=document.createElement('span');caption.textContent=text;
  const toggle=document.createElement('input');toggle.type='checkbox';toggle.id='settings-notifications-'+key;toggle.disabled=true;
  toggle.setAttribute('role','switch');toggle.setAttribute('aria-describedby',notificationStatus.id);toggle.setAttribute('aria-checked','false');
  toggle.onchange=()=>{toggle.setAttribute('aria-checked',String(toggle.checked));loadNotifications({[key]:toggle.checked});};
  label.append(caption,toggle);notificationSection.append(label);notificationToggles.set(key,toggle);
 }
 notificationSection.append(notificationStatus);updatesDialog.append(notificationSection);
 let notificationsBusy=false,notificationState=null;
 async function loadNotifications(patch){
  if(notificationsBusy)return;
  notificationsBusy=true;notificationSection.setAttribute('aria-busy','true');
  for(const toggle of notificationToggles.values())toggle.disabled=true;
  setText(notificationStatus,patch?'Đang lưu…':'Đang tải…');
  try{
   const state=await window.monitorControl.notificationSettings(patch);
   if(state.error)throw new Error(state.error);
   if(typeof state.questions!=='boolean'||typeof state.completions!=='boolean')throw new Error('Chưa đọc được cài đặt thông báo.');
   notificationState={questions:state.questions,completions:state.completions};
   setText(notificationStatus,patch?'Đã lưu.':'');
  }catch(error){setText(notificationStatus,error.message||'Chưa cập nhật được cài đặt thông báo.');}
  finally{
   notificationsBusy=false;notificationSection.setAttribute('aria-busy','false');
   for(const [key,toggle]of notificationToggles){toggle.checked=notificationState?.[key]??false;toggle.disabled=!notificationState;toggle.setAttribute('aria-checked',String(toggle.checked));}
  }
 }
 if(nativeNotifications){
  const link=document.createElement('a');link.className='settings-download';
  link.href=nativeNotifications[1].toLowerCase()+'://settings/notifications';link.textContent='Quyền thông báo của hệ thống';
  notificationSection.append(link);
 }
 const desktopSection=document.createElement('section');desktopSection.className='settings-pet';desktopSection.hidden=androidPlatform;
 const desktopTitle=document.createElement('h3');desktopTitle.textContent='Ứng dụng';
 const startupLabel=document.createElement('label');startupLabel.className='settings-pet-toggle';
 const startupText=document.createElement('span');startupText.textContent='Khởi động cùng Windows';
 const startupToggle=document.createElement('input');startupToggle.type='checkbox';startupToggle.id='settings-startup';startupLabel.append(startupText,startupToggle);
 const startupStatus=document.createElement('p');startupStatus.className='settings-note';startupStatus.setAttribute('role','status');
 const startupModeLabel=document.createElement('label'),startupMode=document.createElement('select');startupMode.id='settings-startup-mode';startupModeLabel.append(document.createTextNode('Khi khởi động'));for(const[value,text]of [['tray','Chỉ ở tray'],['window','Mở cửa sổ']]){const option=document.createElement('option');option.value=value;option.textContent=text;startupMode.append(option);}startupModeLabel.append(startupMode);
 desktopSection.append(desktopTitle,startupLabel,startupModeLabel,startupStatus);updatesDialog.append(desktopSection);
 let desktopBusy=false,desktopSupported=true;
 async function loadDesktop(patch){
  if(androidPlatform||desktopBusy)return;desktopBusy=true;startupToggle.disabled=startupMode.disabled=true;
  try{const state=await window.monitorControl.desktopSettings(patch);startupToggle.checked=!!state.enabled;startupMode.value=state.show_window?'window':'tray';desktopSupported=state.supported!==false;setText(startupStatus,state.error||'Đóng cửa sổ để ẩn xuống tray. Chọn Thoát trong menu tray để dừng ứng dụng.');}
  catch(error){setText(startupStatus,error.message||'Chưa đọc được cài đặt ứng dụng.');}
  finally{desktopBusy=false;startupToggle.disabled=!desktopSupported;startupMode.disabled=!desktopSupported||!startupToggle.checked;}
 }
 startupToggle.onchange=()=>loadDesktop({startup:startupToggle.checked});
 startupMode.onchange=()=>loadDesktop({show_window:startupMode.value==='window'});
 const watchdogSection=document.createElement('section');watchdogSection.className='settings-pet';watchdogSection.hidden=androidPlatform;
 const watchdogTitle=document.createElement('h3');watchdogTitle.textContent='Tự tiếp tục công việc';
 const watchdogLabel=document.createElement('label');watchdogLabel.className='settings-pet-toggle';
 const watchdogText=document.createElement('span');watchdogText.textContent='Tiếp tục chat Desktop bị lỗi tạm thời';
 const watchdogToggle=document.createElement('input');watchdogToggle.type='checkbox';watchdogToggle.id='settings-watchdog';watchdogToggle.disabled=true;watchdogToggle.setAttribute('role','switch');watchdogLabel.append(watchdogText,watchdogToggle);
 const watchdogStatus=document.createElement('p');watchdogStatus.className='settings-note';watchdogStatus.setAttribute('role','status');
 watchdogSection.append(watchdogTitle,watchdogLabel,watchdogStatus);updatesDialog.append(watchdogSection);
 let watchdogBusy=false;
 async function loadWatchdog(patch){if(watchdogBusy)return;watchdogBusy=true;watchdogToggle.disabled=true;try{const state=await window.monitorControl.watchdogSettings(patch);watchdogToggle.checked=state.enabled===true;watchdogToggle.setAttribute('aria-checked',String(watchdogToggle.checked));const alert=state.last_alert,receipt=state.last_dispatch;setText(watchdogStatus,state.last_error?'Chưa đọc được kết nối Desktop. Sẽ tự kiểm tra lại.':alert?'Chat '+String(alert.thread_id||'').slice(0,8)+' chưa có tiến triển '+Math.floor((alert.idle_seconds||0)/60)+' phút. Chỉ cảnh báo, không dừng lệnh.':receipt?'Lần khôi phục cuối: '+({accepted:'đã gửi',uncertain:'chưa rõ kết quả, không gửi lại',rejected:'không gửi vì trạng thái đã đổi'}[receipt.state]||receipt.state):'Chờ đúng thời điểm reset khi hết hạn mức. Không tự duyệt, dừng hay gửi lại thao tác chưa rõ kết quả.');}catch(error){setText(watchdogStatus,error.message||'Chưa đọc được trạng thái tự tiếp tục.');}finally{watchdogBusy=false;watchdogToggle.disabled=false;}}
 watchdogToggle.onchange=()=>loadWatchdog({enabled:watchdogToggle.checked});
 const petSection=document.createElement('section');petSection.className='settings-pet';petSection.hidden=androidPlatform;
 const petTitle=document.createElement('h3');petTitle.textContent='Pet trên máy tính';
 const petEnableLabel=document.createElement('label');petEnableLabel.className='settings-pet-toggle';
 const petEnableText=document.createElement('span');petEnableText.textContent='Hiện pet';
 const petEnable=document.createElement('input');petEnable.type='checkbox';petEnable.id='settings-pet-enabled';petEnableLabel.append(petEnableText,petEnable);
 const petChoiceLabel=document.createElement('div');petChoiceLabel.className='settings-pet-choices';
 const petChoiceTitle=document.createElement('p');petChoiceTitle.id='settings-pet-characters-title';petChoiceTitle.textContent='Chọn hình pet';
 const petChoice=document.createElement('div');petChoice.id='settings-pet-character';petChoice.className='settings-pet-grid';petChoice.setAttribute('role','group');petChoice.setAttribute('aria-labelledby',petChoiceTitle.id);petChoiceLabel.append(petChoiceTitle,petChoice);
 const petCards=new Map();let pendingPetCharacter='';
 const petMotionLabel=document.createElement('label');petMotionLabel.textContent='Chuyển động';
 const petMotion=document.createElement('select');petMotion.id='settings-pet-motion';
 for(const [value,label] of [['system','Theo hệ thống'],['on','Giảm chuyển động'],['off','Đầy đủ']]){const option=document.createElement('option');option.value=value;option.textContent=label;petMotion.append(option);}petMotionLabel.append(petMotion);
 const petStatus=document.createElement('p');petStatus.className='settings-note';petStatus.setAttribute('role','status');
 const petSizeLabel=document.createElement('label');petSizeLabel.textContent='Kích thước';
 const petSize=document.createElement('select');petSize.id='settings-pet-size';
 for(const [value,label] of [[128,'Nhỏ'],[160,'Vừa'],[192,'Lớn']]){const option=document.createElement('option');option.value=String(value);option.textContent=label;petSize.append(option);}petSizeLabel.append(petSize);
 const petShow=document.createElement('button');petShow.type='button';petShow.className='settings-check';petShow.textContent='Hiện lại pet';
 petSection.append(petTitle,petEnableLabel,petChoiceLabel,petSizeLabel,petMotionLabel,petShow,petStatus);updatesDialog.append(petSection);
 let petBusy=false,petState=null;
 function renderPet(){
  petEnable.disabled=petMotion.disabled=petSize.disabled=petShow.disabled=petBusy||petState?.available===false;
  setAttribute(petChoice,'aria-busy',String(petBusy));
  for(const [id,card]of petCards){card.disabled=petBusy||petState?.available===false;setAttribute(card,'aria-pressed',String(id===petState?.character));card.classList.toggle('is-pending',petBusy&&id===pendingPetCharacter);}
  petShow.hidden=!petState?.enabled;
  if(petState){petEnable.checked=!!petState.enabled;petMotion.value=petState.reduced_motion||'system';petSize.value=String(petState.logical_size||160);}
  setText(petStatus,petBusy?'Đang cập nhật…':petState?.error||(!petState?'':petState.enabled?'Kéo pet để di chuyển; bấm phải để đổi nhanh hoặc ẩn.':'Bật để pet hiển thị trạng thái công việc.'));
 }
 async function loadPet(patch){
  if(androidPlatform||petBusy)return;pendingPetCharacter=patch?.character||'';petBusy=true;renderPet();
  try{
   petState=await window.monitorControl.petSettings(patch);
   const choices=petState.characters||[];
   if(JSON.stringify(choices)!==petChoice.dataset.choices){
    const ids=new Set();for(const item of choices){if(typeof item.id!=='string')continue;ids.add(item.id);let card=petCards.get(item.id);if(!card){card=document.createElement('button');card.type='button';card.className='settings-pet-card';card.dataset.character=item.id;card.onclick=()=>{if(item.id!==petState?.character)loadPet({character:item.id});};petCards.set(item.id,card);petChoice.append(card);}card.setAttribute('aria-label',item.name||'Pet');card.title=item.name||'Pet';
     let thumbnail='';try{const url=new URL(item.thumbnail_url,location.origin);if(url.origin===location.origin&&url.pathname==='/api/control/pet/preview'&&url.searchParams.get('id')===item.id&&[...url.searchParams.keys()].length===1&&!url.hash)thumbnail=url.pathname+url.search;}catch{}
     if(card.dataset.thumbnail!==thumbnail){card.replaceChildren();card.classList.remove('image-error');card.dataset.thumbnail=thumbnail;if(thumbnail){const image=document.createElement('img');image.alt='';image.width=image.height=160;image.loading='lazy';image.decoding='async';image.src=thumbnail;image.onerror=()=>{card.classList.add('image-error');card.title=(item.name||'Pet')+' · Chưa tải được ảnh';};card.append(image);}else card.classList.add('image-error');}
    }for(const[id,card]of petCards)if(!ids.has(id)){card.remove();petCards.delete(id);}petChoice.dataset.choices=JSON.stringify(choices);
   }
  }catch(error){petState={...(petState||{}),error:error.message||'Chưa kết nối được pet.'};}
  finally{petBusy=false;pendingPetCharacter='';renderPet();}
 }
 petChoice.onkeydown=event=>{const cards=[...petCards.values()],index=cards.indexOf(document.activeElement);if(index<0||petBusy)return;const columns=getComputedStyle(petChoice).gridTemplateColumns.split(' ').filter(Boolean).length||4;let next=index;if(event.key==='ArrowRight')next++;else if(event.key==='ArrowLeft')next--;else if(event.key==='ArrowDown')next+=columns;else if(event.key==='ArrowUp')next-=columns;else if(event.key==='Home')next=0;else if(event.key==='End')next=cards.length-1;else return;event.preventDefault();cards[Math.max(0,Math.min(cards.length-1,next))]?.focus();};
 petEnable.onchange=()=>loadPet({enabled:petEnable.checked});petMotion.onchange=()=>loadPet({reduced_motion:petMotion.value});petSize.onchange=()=>loadPet({logical_size:Number(petSize.value)});petShow.onclick=()=>loadPet({show:true});
 function safeReleaseLink(value){try{const url=new URL(value);return url.protocol==='https:'&&url.hostname==='github.com'&&!url.port&&!url.username&&!url.password&&!url.search&&!url.hash&&/^\/riseongamestudio\/(?:cockdex|codex-cockpit)\/releases\//i.test(url.pathname)?url.href:'';}catch{return '';}}
 function versionParts(value){
  if(typeof value!=='string'||value.length>100)return null;
  const match=/^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/.exec(value);
  if(!match)return null;const pre=match[4]?.split('.')||[];
  if(pre.some(part=>/^\d+$/.test(part)&&part.length>1&&part[0]==='0'))return null;
  return {core:match.slice(1,4),pre};
 }
 function numericVersionCompare(a,b){return a.length!==b.length?Math.sign(a.length-b.length):a===b?0:a>b?1:-1;}
 function newerVersion(candidate,current){
  const a=versionParts(candidate),b=versionParts(current);if(!a||!b)return false;
  for(let i=0;i<3;i++){const order=numericVersionCompare(a.core[i],b.core[i]);if(order)return order>0;}
  if(!a.pre.length||!b.pre.length)return !a.pre.length&&!!b.pre.length;
  for(let i=0;i<Math.max(a.pre.length,b.pre.length);i++){
   if(a.pre[i]===undefined)return false;if(b.pre[i]===undefined)return true;
   const x=a.pre[i],y=b.pre[i];if(x===y)continue;const xn=/^\d+$/.test(x),yn=/^\d+$/.test(y);
   return xn&&yn?numericVersionCompare(x,y)>0:xn!==yn?!xn:x>y;
  }return false;
 }
 function suppliedUpdateOrigins(){const origins=[];for(const value of updateOrigins){try{const url=new URL(value);if(['http:','https:'].includes(url.protocol)&&!url.username&&!url.password&&!url.search&&!url.hash&&url.pathname==='/'&&url.origin!==location.origin&&!origins.includes(url.origin))origins.push(url.origin);}catch{}}return origins.slice(0,8);}
 async function probeUpdateOrigins(signal){
  const results=await Promise.all(suppliedUpdateOrigins().map(async origin=>{
   const abort=new AbortController(),cancel=()=>abort.abort(),timeout=setTimeout(cancel,1500);signal.addEventListener('abort',cancel,{once:true});if(signal.aborted)abort.abort();
   try{await fetch(new URL('/api/android-update',origin).href,{mode:'no-cors',credentials:'omit',cache:'no-store',signal:abort.signal});return origin;}catch{return '';}finally{clearTimeout(timeout);signal.removeEventListener('abort',cancel);}
  }));return new Set(results.filter(Boolean));
 }
 function validLocalAndroidUpdate(){
  const info=localAndroidUpdate;
  return !!nativeAndroidVersion&&info?.available===true&&newerVersion(info.version,nativeAndroidVersion)&&info.download_path==='/download/Cockdex-android.apk'&&Number.isInteger(info.version_code)&&info.version_code>0&&Number.isSafeInteger(info.size)&&info.size>0&&/^[a-f0-9]{64}$/i.test(info.sha256||'');
 }
 function localAndroidLink(){
  if(!validLocalAndroidUpdate())return '';
  const info=localAndroidUpdate;
  // Old native WebViews only route cross-origin links to the external browser.
  // Origins come exclusively from this authenticated PC's connection-info.
  const origins=suppliedUpdateOrigins().filter(origin=>reachableUpdateOrigins.has(origin)).map(origin=>new URL(origin));
  origins.sort((a,b)=>Number(b.hostname.endsWith('.ts.net'))-Number(a.hostname.endsWith('.ts.net')));
  const origin=!newerVersion('0.1.20',nativeAndroidVersion)?location.origin:origins[0]?.origin;
  return origin?new URL(info.download_path,origin).href:'';
 }
 function renderUpdates(){
  const state=updatesState||{},webAndroid=androidPlatform&&!nativeAndroidVersion,current=androidPlatform?appVersion:state.current||appVersion;
  const platform=androidPlatform?'android':'windows',latestKey=platform+'_latest',selectedLatest=Object.hasOwn(state,latestKey)?state[latestKey]:state.latest;
  const selectedLink=versionParts(selectedLatest)?safeReleaseLink(androidPlatform?state.android_url:state.windows_url):'';
  const releaseAvailable=!!selectedLink&&(nativeAndroidVersion?newerVersion(selectedLatest,nativeAndroidVersion):webAndroid?false:!!state.available);
  const localAvailable=validLocalAndroidUpdate();
  const releaseLink=releaseAvailable||webAndroid?selectedLink:'';
  const localLink=localAndroidLink(),useLocal=!!localLink&&!releaseLink;
  const available=releaseAvailable||localAvailable,latest=useLocal||localAvailable&&!releaseAvailable?localAndroidUpdate.version:selectedLatest;
  setText(updatesVersion,webAndroid?'Cockdex Web · Android':current?'Phiên bản '+current+(androidPlatform?' · Android':' · Windows'):'Đang tải phiên bản Windows…');
  updatesCheck.disabled=updatesBusy||!!state.checking;
  setText(updatesStatus,updatesBusy||state.checking?'Đang kiểm tra…':available?'Có phiên bản '+latest+'.':state.error?'Chưa kiểm tra được. '+state.error:webAndroid&&releaseLink?'APK Android '+selectedLatest+' có sẵn để tải.':selectedLink&&!webAndroid?'Bạn đang dùng phiên bản mới nhất.':state.last_checked||selectedLatest?'Chưa có bản '+(androidPlatform?'Android':'Windows')+' có thể tải.':'Kiểm tra bản phát hành mới cho ứng dụng.');
  updatesButton.classList.toggle('has-update',available);setAttribute(updatesButton,'aria-label',available?'Cài đặt · Có bản cập nhật':'Cài đặt');
  const link=releaseLink||(useLocal?localLink:'');
  if(link)updatesDownload.href=nativeAndroidVersion&&!newerVersion('0.1.20',nativeAndroidVersion)?'cockdex://external?url='+encodeURIComponent(link):link;else updatesDownload.removeAttribute('href');
  setHidden(updatesDownload,!link);setText(updatesDownload,useLocal?'Tải APK Android '+localAndroidUpdate.version+' từ PC':androidPlatform?'Tải APK Android':'Tải bản Windows');
  setText(updatesNote,useLocal?'Nguồn tải: PC đã ghép · '+new URL(localLink).host+'. Tải xong, mở APK để cập nhật ứng dụng.':localAvailable&&!link?'PC có APK mới. Chưa có địa chỉ tải mở được ngoài ứng dụng; kiểm tra kết nối LAN hoặc Tailscale rồi thử lại.':'Khi có bản mới, tải bộ cài rồi cập nhật thủ công.');
  setHidden(manualUpdate,!localAvailable||!!link);if(localAvailable&&!link){const value=new URL('/download/Cockdex-android.apk',location.origin).href;if(manualUpdateURL.value!==value)manualUpdateURL.value=value;}
 }
 async function checkUpdates(force=false,started=Date.now()){
  if(updatesBusy)return;clearTimeout(updatesTimer);updatesBusy=true;renderUpdates();
  const abort=new AbortController(),timeout=setTimeout(()=>abort.abort(),Math.min(4500,Math.max(50,8000-(Date.now()-started))));
  try{
   const options={credentials:'same-origin',cache:'no-store',signal:abort.signal};
   const results=await Promise.allSettled([fetch('/api/control/updates'+(force?'?force=1':''),options),...(nativeAndroidVersion?[fetch('/api/android-update',options).then(async response=>response.ok?response.json():null),fetch('/api/control/connection-info',options).then(async response=>response.ok?response.json():null)]:[])]);
   if(nativeAndroidVersion){
    localAndroidUpdate=results[1].status==='fulfilled'?results[1].value:null;
    updateOrigins=results[2].status==='fulfilled'&&Array.isArray(results[2].value?.origins)?results[2].value.origins:[];
    reachableUpdateOrigins=newerVersion('0.1.20',nativeAndroidVersion)&&validLocalAndroidUpdate()?await probeUpdateOrigins(abort.signal):new Set();
   }
   if(results[0].status==='rejected')throw results[0].reason;
   const response=results[0].value;
   if(!response.ok){if(response.status===401)updatesStarted=false;throw new Error(response.status===401?'Cần kết nối thiết bị trước.':'Máy chủ chưa trả lời.');}
   updatesState=await response.json();
  }catch(error){updatesState={...(updatesState||{}),checking:false,error:error.name==='AbortError'?'Máy chủ phản hồi quá lâu.':error.message};}
  finally{clearTimeout(timeout);updatesBusy=false;renderUpdates();}
  if(updatesState?.checking&&Date.now()-started<6000&&!document.hidden)updatesTimer=setTimeout(()=>checkUpdates(false,started),2000);
  else if(updatesState?.checking){updatesState={...updatesState,checking:false,error:'Đang kiểm tra ở nền. Bạn có thể kiểm tra lại sau.'};renderUpdates();}
 }
 function initialUpdates(){if(!updatesStarted){updatesStarted=true;checkUpdates();}}
 window.addEventListener('cockdex-update-required',()=>{if(!updatesDialog.open)updatesButton.click();updatesStatus.scrollIntoView?.({block:'nearest'});checkUpdates();});
 updatesButton.onclick=()=>{if(navigation?.defer(()=>updatesButton.click()))return;if(navigation&&!navigation.openLayer('settings'))return;updatesReturn=document.activeElement;closeMobileDrawer();renderUpdates();if(updatesDialog.showModal)updatesDialog.showModal();else updatesDialog.setAttribute('open','');updatesDialog.focus({preventScroll:true});initialUpdates();loadPet();loadDesktop();loadNotifications();if(!androidPlatform)loadWatchdog();
  if(androidPlatform)window.monitorControl?.connectionStatus?.().then(state=>setHidden(unpair,state.local||!state.authenticated)).catch(()=>setHidden(unpair,true));
 };
 function closeSettings(){if(updatesDialog.close)updatesDialog.close();else updatesDialog.removeAttribute('open');navigation?.closeLayer('settings');if(updatesReturn?.isConnected&&!updatesReturn.closest('[inert]'))updatesReturn.focus({preventScroll:true});else by('sidebar-open').focus({preventScroll:true});}
 updatesDialog.addEventListener('close',()=>navigation?.closeLayer('settings'));
 updatesClose.onclick=closeSettings;updatesDialog.addEventListener('click',event=>{if(dialogBackdropClick(event,updatesDialog))closeSettings();});
 updatesDialog.addEventListener('cancel',event=>{event.preventDefault();closeSettings();});
 updatesCheck.onclick=()=>checkUpdates(true);
 function searchBox(open,focus=true){
  if(activePage==='overview'){if(open&&focus){closeMobileDrawer();overviewOptions.open();by('search').focus({preventScroll:true});}return;}
  setHidden(searchRegion,!open);setAttribute(by('shell-search'),'aria-expanded',String(open));
  if(open&&focus){if(mobile())sidebar(true);by('search').focus({preventScroll:true});}
 }
 function stateOf(session){return pendingIds.has(session.id)?'waiting':session.status;}
 function choose(id){
  if(!/^(?:[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}|unknown)$/.test(id))return;
  if(navigation?.defer(()=>choose(id)))return;
  const alreadySelected=selection===id&&(activePage==='tasks'||overviewIsSplit());
  if(alreadySelected&&navigation?.coalesceHash(id))return;
  const transition=!alreadySelected?navigation?.begin():null;
  if(!overviewIsSplit())applyPage('tasks');if(!alreadySelected)originalOpenTask(id);
  if(transition)navigation.commit(transition);
  closeMobileDrawer();
 }
 function rebuildKnown(){
  const waiting=new Map();
  for(const request of control.pending||[]){
   if(request.state!=='pending')continue;
   const question=['item/tool/requestUserInput','mcpServer/elicitation/request'].includes(request.method);
   if(question||!waiting.has(request.thread_id))waiting.set(request.thread_id,question?'Cần trả lời':'Cần duyệt');
  }
  pendingIds=new Set(waiting.keys());
  const sourceSessions=new Map((data?.sessions||[]).map(session=>[session.id,session]));
  const map=new Map([...sourceSessions].filter(([,s])=>!s.system_probe&&matchesSessionSource(s,settings.source)));
  for(const thread of control.threads||[]){
   const entry=sourceSessions.get(thread.id),indexed=entry?.request_only?null:entry;
   if(!pendingIds.has(thread.id)&&indexed?.system_probe)continue;
   const previous=map.get(thread.id);
   if(!matchesSessionSource(indexed||thread,settings.source))continue;
   if(!firstSeen.has(thread.id))firstSeen.set(thread.id,thread.created_at||data?.now||Date.now()/1000);
   // The rail projects metadata only; it does not duplicate controller messages.
   map.set(thread.id,{...(previous||{}),id:thread.id,cwd:thread.cwd,title:previous?.desktop?previous.title:thread.title||previous?.title,
    status:thread.status,model:thread.model||previous?.model,controlled:true,local:true,request_only:false,
    ...(Object.hasOwn(thread,'turn_status')?{turn_status:thread.turn_status}:{}),
    ...(Object.hasOwn(thread,'turn_error')?{turn_error:thread.turn_error}:{}),
    last_activity:previous?.last_activity||thread.last_activity||firstSeen.get(thread.id)});
  }
  known=[...map.values()].filter(s=>s.title&&!/^Đang đọc nội dung/.test(s.title))
   .map(s=>waiting.has(s.id)?{...s,requestLabel:waiting.get(s.id)}:s);
  known.sort((a,b)=>(pendingIds.has(b.id)?1:0)-(pendingIds.has(a.id)?1:0)||
   compareSessions(a,b,settings.sort,data?.now||Date.now()/1000));
 }
 function filteredSessions(){
  const search=settings.search.trim().toLocaleLowerCase('vi'),now=data?.now||Date.now()/1000;
  return known.filter(session=>{
   if(window.chatFilters&&!window.chatFilters.matches(session))return false;
   if(search&&![session.title,session.cwd,session.id,session.model].join(' ').toLocaleLowerCase('vi').includes(search))return false;
   const state=stateOf(session),recent=['done','stopped','failed','blocked','cancelled'].includes(state)&&now-session.last_activity<=1800;
   return pendingIds.has(session.id)||settings.status==='all'||
    settings.status==='active'&&(['running','idle','loading'].includes(state)||recent)||
    settings.status==='running'&&state==='running'||settings.status==='idle'&&state==='idle'||settings.status==='recent'&&recent;
  });
 }
 function sectionOf(session){if(pendingIds.has(session.id))return 'Cần bạn xử lý';
  if(settings.group==='project')return session.project||session.cwd?.replace(/\\/g,'/').split('/').at(-1)||'Không rõ dự án';
  if(settings.group==='model')return session.model||'Không rõ model';
  if(settings.group==='status')return labels[stateOf(session)]||stateOf(session);
  if(settings.group==='account')return session.current_account||'Chưa có tài khoản';
  return (data?.now||Date.now()/1000)-(session.last_activity||0)<86400?'Gần đây':'Trước đó';}
 function update(next){
  data=next;rebuildKnown();window.chatFilters?.update({accounts:next.accounts||[],sessions:known});renderList();renderOverview();
  const health=next.pool_health||{},percent=value=>value==null?'—':numberFormat.format(value)+'%';
  setText(by('mobile-weekly'),percent(health.weekly_remaining));setText(by('mobile-hourly'),percent(health.hourly_remaining));
  setText(by('mobile-auth'),String(health.auth_errors??'—'));
  const authError=health.auth_errors>0;
  if(by('mobile-auth').classList.contains('error')!==authError)by('mobile-auth').classList.toggle('error',authError);
  renderHeader();mount();
 }
 function renderList(){
  const list=by('collection'),wanted=new Set(),children=[],groups=new Map();
  for(const session of filteredSessions()){const name=sectionOf(session);if(!groups.has(name))groups.set(name,[]);groups.get(name).push(session);}
  const combinedRecent=settings.group==='none'&&groups.keys().next().value==='Gần đây';
  const caption=document.querySelector('.sidebar-caption>span');if(caption)setText(caption,combinedRecent?'Các cuộc trò chuyện · Gần đây':'Các cuộc trò chuyện');
  for(const [section,sessions]of groups){
   let heading=headings.get(section);
   if(!heading){heading=document.createElement('div');heading.className='chat-list-heading';heading.textContent=section;headings.set(section,heading);}
   if(!combinedRecent||section!=='Gần đây')children.push(heading);
   for(const session of sessions){
    let row=rows.get(session.id);
    if(!row){
     row=document.createElement('button');row.type='button';row.dataset.session=session.id;
     const dot=document.createElement('i'),title=document.createElement('span'),meta=document.createElement('span');
     title.className='chat-list-title';meta.className='chat-list-meta';dot.setAttribute('aria-hidden','true');
     row.append(dot,title,meta);row.onclick=()=>choose(session.id);rows.set(session.id,row);
    }
    wanted.add(session.id);
    const state=stateOf(session),title=sessionTitle(session),selected=session.id===selection;
    setClass(row,'chat-list-row '+state+(selected?' active':''));setAttribute(row,'aria-current',String(selected));
    setText(row.children[1],title);
    setText(row.lastChild,session.requestLabel||({running:'Đang chạy',failed:'Lỗi',blocked:'Bị chặn',cancelled:'Đã huỷ'})[state]||'');
    setAttribute(row,'title',title+(session.cwd?'\n'+session.cwd:'')+(session.turn_error?.message?'\n'+session.turn_error.message:''));
    setClass(row.firstChild,'dot '+(state==='waiting'?'stopped':state));children.push(row);
   }
  }
  if(!children.length){
   if(!emptyNode){emptyNode=document.createElement('p');emptyNode.className='empty';}
   const loading=data?.loading_sessions&&!known.length,filtered=known.length||settings.search||settings.status!=='all'||settings.source!=='all'||Object.values(window.chatFilters?.getState()||{}).some(Boolean);
   setText(emptyNode,loading?'Đang đọc danh sách hội thoại…':filtered?'Không có hội thoại khớp bộ lọc.':'Chưa có hội thoại.');children.push(emptyNode);
  }
  // Unchanged polls do not read geometry, assign attributes or detach nodes.
  const current=[...list.children],same=current.length===children.length&&current.every((node,index)=>node===children[index]);
  if(!same){const top=list.scrollTop;children.forEach((child,index)=>place(list,child,index));const keep=new Set(children);
   for(const child of current)if(!keep.has(child)&&!wheelProtected(child))child.remove();
   if(Math.abs(list.scrollTop-top)>.5)list.scrollTop=top;
  }
  for(const [id,row]of rows)if(!wanted.has(id)&&!row.isConnected)rows.delete(id);
  setHidden(by('session-count'),true);
 }
 function renderHeader(){
  scheduleJumpBottom();const session=currentSession();
  const title=activePage==='overview'?'Tất cả phiên':activePage==='accounts'?'Tài khoản':activePage==='stats'?'Thống kê':session?sessionTitle(session):'Cockdex';
  setText(by('shell-chat-title'),title);
  setText(by('shell-chat-model'),'');
  setHidden(by('shell-chat-info'),!session||activePage!=='tasks'&&!overviewIsSplit());
  setAttribute(by('shell-chat-title'),'title',session?.title?sessionTitle(session):title);
  const terminal=['failed','blocked','cancelled'].includes(session?.status),showOutcome=activePage==='tasks'&&terminal;
  setHidden(turnNotice,!showOutcome);
  if(showOutcome){setAttribute(turnNotice,'data-state',session.status);setText(turnNoticeTitle,({failed:'Lượt chạy gặp lỗi',blocked:'Lượt chạy bị chặn',cancelled:'Lượt chạy đã huỷ'})[session.status]);setText(turnNoticeReason,session.turn_error?.message||'');setText(turnNoticeCode,session.turn_error?.code||'');setHidden(turnNoticeReason,!session.turn_error?.message);setHidden(turnNoticeCode,!session.turn_error?.code);}
  syncAgents();renderAgents();syncChatSearch();
 }
 const composerObserver=typeof ResizeObserver==='function'?new ResizeObserver(scheduleJumpBottom):null;
 function decorateComposer(){
  for(const form of document.querySelectorAll('#controlled-detail .control-composer,#readonly-detail .control-composer')){
   composerObserver?.observe(form);
  }
 }
 function select(id){if(selection!==id){selection=id;selectedSession=null;try{localStorage.setItem('monitor-selected-chat',id);}catch{}}
  mount();renderList();renderHeader();}
 const readReceipts=new Set();
 function acknowledgeRead(id,revision,status){
  if(document.hidden||activePage!=='tasks'&&!overviewIsSplit()||id!==selection||!revision||!window.monitorControl?.markRead)return;
  const key=id+':'+revision+':'+status;if(readReceipts.has(key))return;readReceipts.add(key);
  if(readReceipts.size>300)readReceipts.delete(readReceipts.values().next().value);
  window.monitorControl.markRead(id,String(revision)).catch(()=>readReceipts.delete(key));
 }
 function acknowledgeControlled(){const thread=control.threads?.find(item=>item.id===selection),pending=control.pending?.find(item=>item.thread_id===selection&&item.state==='pending');if(thread)acknowledgeRead(thread.id,pending?.key||thread.messages?.at(-1)?.id,thread.status);}
 function detailRendered(session){if(session?.id===selection){selectedSession=session;renderHeader();}mount();if(session){window.monitorControl?.observeThreadState?.(session.id,session.status);acknowledgeRead(session.id,String(session.entries_seen??''),session.status);}}
 function mount(){
  if(activePage!=='tasks'&&!overviewIsSplit())return;
  const owned=!!window.monitorControl?.owns(selection),show=!!selection;
  setHidden(by('shell-welcome'),show);setHidden(by('detail'),!show||owned);
  setHidden(by('controlled-detail'),!show||!owned);setHidden(by('readonly-detail'),!show||owned);
  const host=owned?by('controlled-detail'):by('readonly-detail'),key=selection+':'+owned;
  if(show&&mounted!==key&&window.monitorControl){mounted=key;window.monitorControl.embed(host,selection);}
  window.monitorControl?.syncTranscriptHost?.();
  decorateComposer();scheduleJumpBottom();
 }
 const overviewButton=document.createElement('button');overviewButton.type='button';overviewButton.id='page-overview';overviewButton.className='nav-item';
 overviewButton.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></svg><span>Tất cả phiên</span>';
 document.querySelector('.sidebar-nav').prepend(overviewButton);
 const overview=document.createElement('section');overview.id='overview-workspace';overview.className='overview-workspace';overview.hidden=true;overview.setAttribute('aria-label','Tất cả phiên');
 const overviewHeading=document.createElement('div');overviewHeading.className='overview-heading';
 const overviewTitle=document.createElement('h2');overviewTitle.textContent='Tất cả phiên';
 const overviewCount=document.createElement('span');overviewCount.className='overview-count';overviewCount.setAttribute('role','status');overviewHeading.append(overviewTitle,overviewCount);
 const overviewCards=document.createElement('div');overviewCards.className='overview-collection';overviewCards.id='overview-collection';
 const overviewMore=document.createElement('button');overviewMore.type='button';overviewMore.className='overview-more';overviewMore.textContent='Xem thêm phiên';
 const overviewToolbar=document.createElement('div');overviewToolbar.className='overview-toolbar';overviewToolbar.setAttribute('aria-label','Tùy chọn hiển thị phiên');
 const overviewBody=document.createElement('div');overviewBody.className='overview-content';
 const overviewList=document.createElement('div');overviewList.className='overview-list';overviewList.append(overviewCards,overviewMore);overviewBody.append(overviewList);
 overview.append(overviewHeading,overviewToolbar,overviewBody);by('workspace').after(overview);
 const originalToolbar=document.querySelector('.toolbar'),searchLabel=by('search').closest('label');
 const overviewLabels=['status','group','sort','view','density','window','source'].map(id=>by(id).closest('label'));
 const displayPanel=by('display-panel');
 const overviewOptions=window.createViewOptions({host:overviewToolbar,title:'Tùy chọn hiển thị',view:by('view').closest('label'),sort:by('sort').closest('label'),density:by('density').closest('label'),filters:[]});
 let identityPanelOpen=false;
 let savedToolbar={};try{savedToolbar=JSON.parse(localStorage.getItem('codex-monitor-toolbar')||'{}');}catch{}
 if(!savedToolbar||typeof savedToolbar!=='object'||Array.isArray(savedToolbar))savedToolbar={};
 let overviewView=savedToolbar.view||'wall',overviewDensity=savedToolbar.density||'medium';
 try{overviewView=localStorage.getItem('monitor-overview-view')||overviewView;overviewDensity=localStorage.getItem('monitor-overview-density')||overviewDensity;}catch{}
 if(!['wall','rows','split'].includes(overviewView))overviewView='wall';
 if(!['compact','medium','full'].includes(overviewDensity))overviewDensity='medium';
 function overviewIsSplit(){return activePage==='overview'&&settings.view==='split'&&!mobile();}
 function overviewViewValue(){return mobile()&&settings.view==='split'?'rows':settings.view;}
 function layoutOverview(){
  const shown=activePage==='overview',workspace=by('workspace'),split=overviewIsSplit();
  if(shown){
   // Display the effective phone mode without overwriting the desktop preference.
   setHidden(by('view').querySelector('option[value="split"]'),mobile());
   by('view').value=overviewViewValue();
   if(searchLabel.parentElement!==overviewOptions.filterBody){
    overviewOptions.filterBody.prepend(searchLabel,...['status','group','window','source'].map(id=>by(id).closest('label')));
    overviewOptions.root.prepend(by('view').closest('label'));
    const identity=document.getElementById('chat-identity-filters');identityPanelOpen=!!identity?.open;
   }
   const displayHost=mobile()?overviewOptions.displayBody:overviewOptions.root;
   for(const name of ['sort','density']){const field=by(name).closest('label');if(field.parentElement!==displayHost){if(mobile())displayHost.append(field);else displayHost.insertBefore(field,overviewOptions.button);}}
   setAttribute(by('search'),'placeholder','Tìm phiên, dự án, tài khoản…');
  }else if(searchLabel.parentElement===overviewOptions.filterBody){
   overviewOptions.close();
   originalToolbar.prepend(searchLabel);displayPanel.prepend(...overviewLabels);
  }
  window.chatFilters?.mount(shown?overviewOptions.filterBody:displayPanel);
  const identity=document.getElementById('chat-identity-filters');
  if(identity&&identity.open!==(shown||identityPanelOpen))identity.open=shown||identityPanelOpen;
  const filters=window.chatFilters?.getState()||{},extra=['status','group','window','source'].filter(key=>settings[key]!==({status:'all',group:'none',window:'2d',source:'all'})[key]).length;
  overviewOptions.setFilterCount(Object.values(filters).filter(Boolean).length+extra);
  setClass(overviewBody,'overview-content '+(settings.view==='wall'?'wall':'rows')+(split?' split':''));
  setAttribute(overview,'data-view',settings.view);setAttribute(overview,'data-density',settings.density);
  if(split){if(workspace.parentElement!==overviewBody)overviewBody.append(workspace);setHidden(workspace,false);}
  else if(workspace.parentElement===overviewBody){overview.before(workspace);setHidden(workspace,activePage!=='tasks');}
 }
 function renderOverview(){
  if(activePage!=='overview'||!data)return;
  layoutOverview();
  renderCollection({...data,accounts:data.accounts||[],sessions:known},overviewCards);
  const count=filterSessions(known,settings,data.now).length,shown=settings.view==='wall'?Math.min(settings.wallLimit||60,count):count;
  setText(overviewCount,shown<count?shown+' / '+count+' phiên':count+' phiên');setHidden(overviewMore,shown>=count);
  if(overviewIsSplit())mount();
 }
 overviewMore.onclick=()=>{settings.wallLimit=(settings.wallLimit||60)+60;renderOverview();if(settings.density==='full')refresh();};
 if(window.IntersectionObserver){const observer=new IntersectionObserver(entries=>{if(activePage==='overview'&&!overviewMore.hidden&&entries.some(entry=>entry.isIntersecting))overviewMore.click();},{root:overview,rootMargin:'900px 0px'});observer.observe(overviewMore);}
 overviewButton.onclick=()=>{if(activePage==='overview')refresh();else setPage('overview');};
 const originalOpenTask=openTask;
 openTask=function(id,trigger){if(activePage==='overview'){choose(id);return;}return originalOpenTask(id,trigger);};
 const originalApplyPage=applyPage;
 applyPage=function(name){
  if(activePage==='overview'&&!navigation?.replaying){overviewView=settings.view;overviewDensity=settings.density;}
  settings.view=name==='overview'?overviewView:'split';settings.density=name==='overview'?overviewDensity:'compact';
  by('view').value=settings.view;by('density').value=settings.density;applyView();
  originalApplyPage(name);setHidden(overview,name!=='overview');overviewButton.classList.toggle('active',name==='overview');
  if(name==='overview'){overviewButton.setAttribute('aria-current','page');renderOverview();epoch++;queueMicrotask(()=>refresh());}else overviewButton.removeAttribute('aria-current');
  app.classList.toggle('overview-page',name==='overview');setHidden(document.querySelector('.toolbar'),false);layoutOverview();
  setHidden(by('shell-chat-model'),true);setHidden(document.querySelector('.shell-footer'),name!=='tasks');
  if(name==='tasks')mount();renderHeader();closeMobileDrawer();};
 const newChat=()=>{if(navigation?.defer(newChat))return;closeMobileDrawer();if(navigation?.defer(newChat))return;window.monitorControl?.newChat();};
 by('shell-new').onclick=by('shell-welcome-new').onclick=newChat;
 by('sidebar-open').onclick=()=>sidebar(mobile()?!drawerOpen():true);
 by('sidebar-close').onclick=()=>sidebar(false);by('sidebar-scrim').onclick=()=>sidebar(false);
 by('shell-search').onclick=()=>searchBox(searchRegion.hidden||document.activeElement!==by('search'));
 const filterAnchor=by('shell-filter').parentElement;filterAnchor.classList.add('display-control');filterAnchor.append(by('display-panel'));
 setAttribute(by('shell-filter'),'aria-controls','display-panel');setAttribute(by('shell-filter'),'aria-expanded','false');
 by('shell-filter').onclick=()=>{
  if(activePage==='overview'){closeMobileDrawer();overviewOptions.open();return;}
  const panel=by('display-panel'),open=panel.hidden;
  if(open){const bounds=filterAnchor.getBoundingClientRect();panel.style.maxHeight=Math.max(120,window.innerHeight-bounds.bottom-16)+'px';}
  toggleDisplay(open);
 };
 for(const key of ['view','density'])by(key).addEventListener('change',()=>{if(activePage==='overview'){
  overviewView=settings.view;overviewDensity=settings.density;
  try{localStorage.setItem('monitor-overview-view',overviewView);localStorage.setItem('monitor-overview-density',overviewDensity);}catch{}
  layoutOverview();renderOverview();
 }});
 by('shell-phone').onclick=()=>window.monitorControl?.pairPhone();
 function renderThreadInfo(){
  const session=currentSession();infoBody.replaceChildren();if(!session)return;
  for(const [name,value]of [['Tên',sessionTitle(session)],['Thư mục làm việc',session.cwd],['Model',session.model],['Trạng thái',session.requestLabel||labels[session.status]]]){
   if(!value)continue;const term=document.createElement('dt'),description=document.createElement('dd');term.textContent=name;description.textContent=value;infoBody.append(term,description);
  }
  const state=window.monitorControl?.agentStopState?.(),available=state?.thread_id===selection&&state.available;setHidden(infoAgentActions,!available);infoAgentStop.disabled=!available||state.disabled;setText(infoAgentStopNotice,({sending:'Đang gửi yêu cầu tới chat cha…',routed:'Chat cha đã nhận yêu cầu; chưa xác nhận agent đã dừng.',uncertain:'Chưa xác định kết quả; không gửi lại tự động.',failed:'Chưa gửi được yêu cầu.'})[state?.state]||'');
 }
 setAttribute(by('sidebar-open'),'aria-controls','app-sidebar');
 searchRegion.id='sidebar-search-region';setAttribute(by('shell-search'),'aria-controls',searchRegion.id);
 document.addEventListener('keydown',event=>{
  if(updatesDialog.open||agentDialog.open||document.querySelector('.view-options-panel[open]'))return;
  const editing=!!event.target.closest?.('input,textarea,select,[contenteditable]');
  if((event.key==='/'&&!event.ctrlKey&&!event.altKey&&!event.metaKey&&!editing)||
     event.key.toLowerCase()==='k'&&(event.ctrlKey||event.metaKey)){
   event.preventDefault();searchBox(true);return;
  }
  if(event.key==='Escape'&&!searchRegion.hidden&&by('display-panel').hidden&&!by('search').value){
   searchBox(false,false);by('shell-search').focus({preventScroll:true});event.preventDefault();event.stopPropagation();
  }
  if(event.key==='Escape'&&activePage==='overview'&&document.activeElement===by('search')&&!by('search').value){
   by('shell-search').focus({preventScroll:true});event.preventDefault();event.stopPropagation();
  }
 },true);
 document.addEventListener('keydown',event=>{
  if(updatesDialog.open||agentDialog.open||document.querySelector('.view-options-panel[open]'))return;
  if(!mobile()||!drawerOpen())return;
  if(event.key==='Escape'){sidebar(false);event.preventDefault();event.stopPropagation();return;}
  if(event.key==='Tab'){
   const nodes=[...rail.querySelectorAll('button:not(:disabled),input:not(:disabled),select:not(:disabled),a[href]')]
    .filter(node=>!node.closest('[hidden]')&&getComputedStyle(node).display!=='none');
   const first=nodes[0],last=nodes.at(-1);
   if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}
   else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}
  }
 });
 window.addEventListener('monitor-control-state',event=>{control=event.detail;rebuildKnown();window.chatFilters?.update({accounts:data?.accounts||[],sessions:known});renderList();mount();renderOverview();renderHeader();queueMicrotask(()=>{if(document){decorateComposer();acknowledgeControlled();}});initialUpdates();});
 window.addEventListener('monitor-pair-count',event=>{
  const count=event.detail;
  setHidden(pairingCount,!count);setText(pairingCount,count?String(count):'');
  setText(pairingLabel,count?'Duyệt ghép nối':'Ghép điện thoại');
  pairingButton.classList.toggle('pair-pending',count>0);
  const label=count?count+' yêu cầu ghép nối đang chờ duyệt':'Ghép điện thoại';
  setAttribute(pairingButton,'aria-label',label);setAttribute(pairingButton,'title',label);
 });
 window.addEventListener('chat-filters-change',()=>{renderList();renderOverview();});
 window.addEventListener('monitor-control-select',event=>choose(event.detail.thread_id));
 function viewport(){
  if(!document||!document.documentElement)return;
  const height=Math.round(window.visualViewport?.height||window.innerHeight);
  if(height!==viewportHeight){viewportHeight=height;document.documentElement.style.setProperty('--app-height',height+'px');}
  const editing=!!document.activeElement?.closest('textarea,input:not([type=checkbox]):not([type=radio])');
  // An IME changes height within a layout. A new width/orientation needs its
  // own baseline, including when an input retains focus during rotation.
  const layoutKey=Math.round(window.innerWidth)+':'+(window.screen?.orientation?.type||'');
  // Resize signals may arrive separately. Do not seed/grow a new baseline
  // from the taller stale member while layout and visual heights disagree.
  const layoutHeight=Math.min(window.innerHeight,height);
  if(layoutKey!==viewportLayoutKey){
   viewportLayoutKey=layoutKey;fullViewportHeight=layoutHeight;viewportLayoutPending=true;
   const generation=++viewportLayoutGeneration;
   // Orientation/width can arrive before both heights. Reconcile once after
   // two frames; ordinary same-width IME resizes never reopen this window.
   requestAnimationFrame(()=>requestAnimationFrame(()=>{
    if(generation!==viewportLayoutGeneration)return;
    fullViewportHeight=Math.min(window.innerHeight,Math.round(window.visualViewport?.height||window.innerHeight));
    viewportLayoutPending=false;viewport();
   }));
  }
  else fullViewportHeight=Math.max(fullViewportHeight,layoutHeight);
  const keyboard=!viewportLayoutPending&&mobile()&&editing&&height<fullViewportHeight*.8;
  if(document.documentElement.classList.contains('keyboard-open')!==keyboard)document.documentElement.classList.toggle('keyboard-open',keyboard);
  if(keyboard){const target=document.activeElement;if(target?.closest('.control-request,.control-login,.control-create'))requestAnimationFrame(()=>{if(document.activeElement===target&&target.isConnected)target.scrollIntoView?.({block:'center',behavior:'auto'});});}
 }
 function breakpoint(){app.classList.remove('sidebar-open');content.inert=false;
  if(mobile())sidebar(false,false);else{let collapsed=false;try{collapsed=localStorage.getItem('monitor-sidebar-collapsed')==='true';}catch{}sidebar(!collapsed,false);}if(activePage==='overview'){if(data)renderOverview();else layoutOverview();}viewport();}
 window.visualViewport?.addEventListener('resize',viewport);window.addEventListener('resize',viewport);
 window.screen?.orientation?.addEventListener?.('change',viewport);
 const selectionReply=document.createElement('button');selectionReply.type='button';selectionReply.className='selection-reply';selectionReply.textContent='Trả lời đoạn này';selectionReply.hidden=true;document.body.append(selectionReply);let selectedExcerpt='';
 function offerSelectionReply(){const selection=window.getSelection?.(),node=selection?.anchorNode,element=node?.nodeType===1?node:node?.parentElement;const text=selection?.toString().trim();if(!text||!element?.closest('.chat-message,.control-message')||!window.monitorControl?.quoteSelection){selectionReply.hidden=true;return;}selectedExcerpt=text.slice(0,8000);const range=selection.getRangeAt(0),bounds=range.getBoundingClientRect?.();selectionReply.style.left=Math.max(8,Math.min(window.innerWidth-170,bounds?.left||16))+'px';selectionReply.style.top=Math.max(8,Math.min((window.visualViewport?.height||window.innerHeight)-48,(bounds?.bottom||80)+8))+'px';selectionReply.hidden=false;}
 selectionReply.onpointerdown=event=>event.preventDefault();selectionReply.onclick=()=>{window.monitorControl?.quoteSelection(selectedExcerpt);window.getSelection?.()?.removeAllRanges();selectionReply.hidden=true;};
 document.addEventListener('selectionchange',()=>queueMicrotask(offerSelectionReply));document.addEventListener('mouseup',offerSelectionReply);document.addEventListener('touchend',()=>setTimeout(offerSelectionReply,100));
 document.addEventListener('focusin',viewport);document.addEventListener('focusout',()=>queueMicrotask(viewport));
 mobileQuery.addEventListener?.('change',breakpoint);
 function createNavigation(){
  const entries=new Map(),pages=new Set(['overview','tasks','accounts','stats']);
  let current=null,replaying=false,pending=false,transitioning=false,queuedAction=null,serial=0;
  const key=()=>Date.now().toString(36)+'-'+(++serial);
  const route=()=>({page:activePage,selection:selection||''});
  const sameRoute=(left,right)=>left?.page===right?.page&&left?.selection===right?.selection;
  const selectors=['#shell-agents-dialog','#overview-workspace','#overview-workspace .overview-content','#overview-workspace .overview-list','#overview-collection','#collection','#workspace','#accounts-workspace','#stats-workspace','#detail .detail-scroll','#controlled-detail .control-timeline'];
  function capture(){
   const scroll={};for(const selector of selectors){const element=document.querySelector(selector);if(element)scroll[selector]=element.scrollTop;}
   const feeds={};for(const element of document.querySelectorAll('#overview-collection [data-session] .feed'))feeds[element.closest('[data-session]').dataset.session]=element.scrollTop;
   return {statusTab:actionTab,settings:{...settings},filters:window.chatFilters?.getState(),overviewView,overviewDensity,sidebarCollapsed:app.classList.contains('sidebar-collapsed'),scroll,feeds};
  }
  function remember(state){entries.set(state.key,state);while(entries.size>64)entries.delete(entries.keys().next().value);return state;}
  function url(value){return location.pathname+location.search+(value.page==='tasks'&&value.selection?'#s='+encodeURIComponent(value.selection):'#page='+value.page);}
  function write(state,replace){
   current=remember(state);const value={...history.state,cockdexNav:state};delete value.cockpitChatImage;
   history[replace?'replaceState':'pushState'](value,'',url(state.route));
  }
  function saveCurrent(writeHistory=true){
   if(!current)return;
   current=remember({...current,snapshot:capture()});
   if(current.overlay&&current.baseKey&&entries.has(current.baseKey)){
    const base=entries.get(current.baseKey);remember({...base,snapshot:current.snapshot});
   }
   if(writeHistory)history.replaceState({...history.state,cockdexNav:current},'');
  }
  function begin(){
   if(replaying)return null;
   const externalHash=!history.state?.cockdexNav&&!!location.hash;
   // An external replaceState may keep our key but replace its URL. Restore
   // the prior entry's route before committing the newly requested route.
   if(!externalHash&&current&&history.state?.cockdexNav?.key===current.key)history.replaceState(history.state,'',url(current.route));
   saveCurrent(!externalHash);
   transitioning=true;
   return {replace:!!current?.overlay||externalHash,depth:(current?.depth||0)+(current?.overlay?0:1)};
  }
  function commit(transition){if(!transition||replaying)return;write({version:1,key:key(),route:route(),snapshot:capture(),depth:transition.depth},transition.replace);transitioning=false;}
  function defer(action){if(replaying||!pending)return false;queuedAction=action;return true;}
  function coalesceHash(id){
   const params=new URLSearchParams(location.hash.slice(1));
   if(replaying||history.state?.cockdexNav||!current||current.route.selection!==id||(params.get('control')||params.get('s'))!==id)return false;
   // A warm notification may append another hash entry for the chat already open.
   // Return to that owned entry instead of adding a second Back step for the user.
   // The controller has already captured its exact request key from this hash.
   saveCurrent(false);
   if(!current.depth){write(current,true);return true;}
   pending=true;history.go(current.overlay?-2:-1);return true;
  }
  function openLayer(overlay,target='',parentLayer=''){
   if(replaying)return true;
   if(pending)return false;
   if(current?.overlay===overlay&&current.target===target)return true;
   if(overlay==='options'&&parentLayer==='agents'&&current?.overlay==='agents'&&agentDialog.open&&target===agentViewOptions?.panel.id){saveCurrent();const parent=current;write({version:1,key:key(),route:route(),snapshot:capture(),depth:parent.depth+1,overlay,target,parentOverlay:'agents',parentKey:parent.key,baseKey:parent.baseKey||parent.key},false);return true;}
   const transition=begin(),baseKey=current?.overlay?current.baseKey:current.key;
   replaying=true;
   try{
    if(overlay!=='settings')closeDialog(updatesDialog);
    if(overlay!=='agents')closeDialog(agentDialog);
    for(const panel of document.querySelectorAll('.view-options-panel[open]'))if(overlay!=='options'||panel.id!==target)panel.querySelector('.view-options-close')?.click();
   }finally{replaying=false;}
   if(overlay!=='drawer'&&mobile()&&drawerOpen()){replaying=true;try{sidebar(false,false);}finally{replaying=false;}}
   write({version:1,key:key(),route:route(),snapshot:capture(),depth:transition.depth,overlay,target,baseKey},transition.replace);
   transitioning=false;
   return true;
  }
  function closeLayer(overlay,target=''){
   if(replaying||pending||transitioning||current?.overlay!==overlay||current.target!==target)return;
   pending=true;history.back();
  }
  function closeDialog(dialog){if(!dialog.open)return;if(typeof dialog.close==='function')dialog.close();else dialog.removeAttribute('open');}
  function restoreScroll(snapshot,stateKey){
   const restore=()=>{
    if(current?.key!==stateKey)return;
    for(const [selector,top]of Object.entries(snapshot?.scroll||{})){const element=document.querySelector(selector);if(element)element.scrollTop=top;}
    for(const element of document.querySelectorAll('#overview-collection [data-session] .feed')){const id=element.closest('[data-session]').dataset.session;if(Object.hasOwn(snapshot?.feeds||{},id))element.scrollTop=snapshot.feeds[id];}
   };
   restore();requestAnimationFrame(restore);
  }
  function restore(value){
   const state=entries.get(value.key)||value;
   if(!pages.has(state.route?.page))return;
   const snapshot=state.snapshot||{},sameValues=(left,right)=>Object.keys(left).length===Object.keys(right).length&&Object.entries(left).every(([name,value])=>right[name]===value);
   // Closing a layer on an unchanged route needs its scroll/focus restoration,
   // not another render of the underlying page and conversation controller.
   const closeUnchangedLayer=!!current?.overlay&&!state.overlay&&sameRoute(route(),state.route)
    &&(!snapshot.settings||sameValues(settings,snapshot.settings))
    &&(!snapshot.filters||sameValues(window.chatFilters?.getState()||{},snapshot.filters))
    &&(!snapshot.overviewView||snapshot.overviewView===overviewView)
    &&(!snapshot.overviewDensity||snapshot.overviewDensity===overviewDensity);
   current=remember(state);replaying=true;
   try{
    closeDialog(updatesDialog);if(state.overlay!=='agents'&&!(state.overlay==='options'&&state.parentOverlay==='agents'))closeDialog(agentDialog);for(const panel of document.querySelectorAll('.view-options-panel[open]'))panel.querySelector('.view-options-close')?.click();sidebar(mobile()?false:!snapshot.sidebarCollapsed,false);
    if(!['pair','create'].includes(state.overlay))window.monitorControl?.closeModal?.();
    if(snapshot.settings){Object.assign(settings,snapshot.settings);for(const name of ['search','view','density','status','group','sort','window','source'])if(by(name)&&Object.hasOwn(settings,name))by(name).value=name==='view'&&state.route.page==='overview'?overviewViewValue():settings[name];}
    overviewView=snapshot.overviewView||overviewView;overviewDensity=snapshot.overviewDensity||overviewDensity;
    for(const [name,value]of Object.entries(snapshot.filters||{})){const control=by('chat-filter-'+name);if(control&&control.value!==value){control.value=value;control.dispatchEvent(new Event('change',{bubbles:true}));}}
    const id=state.route.selection||'',changed=selection!==id;
    selection=id;selected=id||null;if(changed)selectedSession=null;
    if(!closeUnchangedLayer){rebuildKnown();applyPage(state.route.page);renderList();renderHeader();}
    if(!closeUnchangedLayer&&id&&(state.route.page==='tasks'||overviewIsSplit())){
     if(changed||views.panel.id!==id)originalOpenTask(id);else mount();
    }
    if(state.overlay==='settings')updatesButton.click();else if(state.overlay==='info')openThreadTools('info');else if(state.overlay==='agents'){if(agentDialog.open)selectActionTab(snapshot.statusTab||'info');else openThreadTools(snapshot.statusTab||'info');}else if(state.overlay==='drawer')sidebar(true,false);else if(state.overlay==='options'){if(state.parentOverlay==='agents'){if(!agentDialog.open)openThreadTools('agents');else selectActionTab('agents');}document.querySelector('[aria-controls="'+state.target+'"]')?.click();}else if(state.overlay==='pair')window.monitorControl?.pairPhone(state.target||'');else if(state.overlay==='create')window.monitorControl?.newChat();
    restoreScroll(snapshot,state.key);
   }finally{replaying=false;}
  }
  window.addEventListener('popstate',event=>{
   const value=event.state?.cockdexNav;
   if(value?.version===1&&pages.has(value.route?.page)){
    // Image overlays copy the current route entry; their own listener closes the image.
    if(value.key!==current?.key){saveCurrent(false);restore(value);}
    pending=false;const action=queuedAction;queuedAction=null;if(action)queueMicrotask(action);
   }
  });
  function back(){
   if(pending)return true;
   const image=document.querySelector('.chat-image-viewer[open]');
   if(image){pending=!!history.state?.cockpitChatImage;image.querySelector('.chat-image-close')?.click();return true;}
   if(updatesDialog.open){closeSettings();return true;}
   const options=document.querySelector('.view-options-panel[open]');
   if(options){options.querySelector('.view-options-close')?.click();return true;}
   if(agentDialog.open){closeAgents();return true;}
   const control=document.querySelector('.control-overlay:not([hidden])');
   if(control&&window.monitorControl?.closeModal){pending=!!history.state?.cockpitNewChat;return window.monitorControl.closeModal();}
   if(mobile()&&drawerOpen()){sidebar(false);return true;}
   if(current?.depth>0){saveCurrent();pending=true;history.back();return true;}
   return false;
  }
  const initial=route(),snapshot=capture();
  const existing=history.state?.cockdexNav;
  if(existing?.version===1&&sameRoute(existing.route,initial))write({...existing,snapshot},true);
  else if(initial.page==='tasks'&&initial.selection){
   const rootSnapshot={...snapshot,settings:{...snapshot.settings,view:overviewView,density:overviewDensity}};
   write({version:1,key:key(),route:{page:'overview',selection:''},snapshot:rootSnapshot,depth:0},true);
   write({version:1,key:key(),route:initial,snapshot,depth:1},false);
  }else write({version:1,key:key(),route:initial,snapshot,depth:0},true);
  setPage=function(name){if(activePage===name)return;if(defer(()=>setPage(name)))return;const transition=begin();applyPage(name);commit(transition);};
  window.CockdexNavigation={back,defer,openLayer,closeLayer,get pending(){return pending;},get canGoBack(){return pending||!!current?.overlay||current?.depth>0;}};
  function ownsHash(){
   const state=history.state?.cockdexNav,params=new URLSearchParams(location.hash.slice(1));
   if(state?.version!==1||!current||state.key!==current.key||!sameRoute(state.route,current.route)||!sameRoute(route(),current.route))return false;
   // Action hashes belong to their controller, including a new opaque request
   // for the chat already open. A retained state key cannot consume that action.
   if(['control','request','settings','pair_request'].some(name=>params.has(name)))return false;
   const id=params.get('s'),page=id?'tasks':params.get('page')||'overview';
   if(!pages.has(page)||page!==current.route.page)return false;
   return page!=='tasks'||(id||'')===(current.route.selection||'');
  }
  return {begin,commit,openLayer,closeLayer,defer,coalesceHash,get replaying(){return replaying;},ownsHash};
 }
 settings.view='split';settings.density='compact';if(!Object.hasOwn(savedToolbar,'status'))settings.status='all';
 for(const key of ['view','group','status','density'])by(key).value=settings[key];
 window.chatShell={update,select,detailRendered,requestDetail,choose,overviewIsSplit,openThreadTools:key=>{if(!Object.hasOwn(toolPanels,key))throw new Error('Bảng hội thoại không tồn tại.');return openThreadTools(key);},openAccounts:()=>setPage('accounts'),openSettings:()=>updatesButton.click(),openResume:(argument='')=>{const id=String(argument).trim();if(!id)return searchBox(true,true);if(!validAgentId(id)||!known.some(row=>row.id===id)&&!agentMetadata.has(id))throw new Error('Chỉ mở UUID của hội thoại hiện có trong danh sách đã tải.');return choose(id);},selectedContext:()=>{const session=activePage==='tasks'?currentSession():null;return session?.cwd?{cwd:session.cwd,project:session.project||''}:null;}};
 initializeBrand();
 searchBox(!!settings.search,false);
 if(window.monitorControl)control=window.monitorControl.getState();rebuildKnown();breakpoint();
 window.removeEventListener('hashchange',readHash);
 readHash=function(){if(navigation?.ownsHash())return;const params=new URLSearchParams(location.hash.slice(1)),section=params.get('settings');if(section==='pet'){updatesButton.click();petSection.scrollIntoView?.({block:'start'});return;}if(section==='pair'){history.replaceState(history.state,'',location.pathname+location.search);window.monitorControl?.pairPhone(params.get('pair_request')||'');return;}const id=params.get('s')||params.get('control');if(id)choose(id);else if(['overview','tasks','accounts','stats'].includes(params.get('page')))setPage(params.get('page'));};
 window.addEventListener('hashchange',readHash);
 startMonitor();if(!selection)applyPage('overview');else mount();navigation=createNavigation();
 if(updatesDialog.open)navigation.openLayer('settings');
})();
