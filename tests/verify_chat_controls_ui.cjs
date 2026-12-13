/** Offline native-control UI: real factory, exact requests, stale/race/error boundaries. */
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(path.join(__dirname,'../app/chat-controls.js'),'utf8'),A='00000000-0000-0000-0000-000000000001',B='00000000-0000-0000-0000-000000000002';
const tick=()=>new Promise(resolve=>setTimeout(resolve,0)),clone=value=>JSON.parse(JSON.stringify(value));
async function fixture(){
 const dom=new JSDOM('<div id="host"></div><textarea id="composer"></textarea>',{url:'http://127.0.0.1:8765',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window,d=w.document;
 w.eval(source);let selected=A,hook=null;const calls=[],errors=[],state={};
 for(const id of[A,B])state[id]={thread_id:id,epoch:'native-owner-1',status:{type:'idle'},model:id===A?'native-a':'native-b',effort:'low',goal:{threadId:id,objective:'Goal '+id.slice(-1),status:'active',tokensUsed:17,timeUsedSeconds:5,tokenBudget:1000},observed:{token_usage:{last:{inputTokens:200},total:{totalTokens:90000},model_context_window:1000}}};
 const catalog=[{model:'native-a',name:'Native A',efforts:[{value:'low',description:'Low native'},{value:'high',description:'High native'}]},{model:'native-b',name:'Native B',efforts:[{value:'low'},{value:'max'}]}];
 async function request(route,body){calls.push({route,body:clone(body)});if(hook){const intercepted=await hook(route,body);if(intercepted!==undefined)return intercepted;}const current=state[body.thread_id];if(route.endsWith('/read'))return clone(current);if(route.endsWith('/models'))return{thread_id:body.thread_id,epoch:current.epoch,models:clone(catalog)};assert(route.endsWith('/action'));if(body.action==='configure'){current.model=body.model;current.effort=body.effort;}if(body.action==='goal_clear')current.goal=null;if(body.action==='goal_set'){current.goal=current.goal||{threadId:body.thread_id,tokensUsed:0,timeUsedSeconds:0};for(const [from,to]of[['objective','objective'],['status','status'],['token_budget','tokenBudget']])if(from in body)current.goal[to]=body[from];}return {operation_id:body.operation_id,thread_id:body.thread_id,epoch:body.epoch,state:'accepted',native:{}};}
 const api=w.CockdexChatControls.mount({host:d.getElementById('host'),getThreadId:()=>selected,request,onError:error=>errors.push(error)});await api.select(A);
 const find=label=>[...d.querySelectorAll('button')].find(button=>button.textContent===label||button.getAttribute('aria-label')===label),change=(element,value)=>{element.value=value;element.dispatchEvent(new w.Event('change',{bubbles:true}));},click=async label=>{find(label).click();await tick();await tick();};
 return {dom,w,d,api,calls,errors,state,catalog,find,change,click,setHook(value){hook=value;},async select(id){selected=id;await api.select(id);},close(){api.dispose();dom.window.close();}};
}
function fakeClock(f){let now=0,next=0;const timers=new Map();Object.defineProperty(f.w.performance,'now',{configurable:true,value:()=>now});f.w.setTimeout=(fn,delay)=>{const id=++next;timers.set(id,{fn,delay});return id;};f.w.clearTimeout=id=>timers.delete(id);return{timers,async step(){const first=timers.entries().next().value;assert(first,'expected bounded watch timer');const[id,timer]=first;timers.delete(id);now+=timer.delay;await timer.fn();await tick();return timer.delay;},get now(){return now;}};}
function compactReceipt(f){f.setHook(async(route,body)=>{if(route.endsWith('/action'))return{thread_id:body.thread_id,epoch:body.epoch,operation_id:body.operation_id,state:'accepted',compaction_baseline:0};});}
function pointer(f,element,type,x,y,id=1){const event=new f.w.MouseEvent(type,{bubbles:true,clientX:x,clientY:y});Object.defineProperty(event,'pointerId',{value:id});element.dispatchEvent(event);}
(async()=>{
 {
  const f=await fixture();try{
   const id='gpt-6.3-astra';f.catalog.push({model:id,efforts:[{value:'low'},{value:'medium'}]});Object.assign(f.state[A],{model:id,effort:'medium'});await f.api.refresh();
   const picker=f.d.querySelector('.cc-picker-button');assert.equal(picker.textContent,'6.3 Astra Medium');picker.click();await tick();
   const panel=f.d.querySelector('dialog[open] .cc-quick-picker');assert(panel);assert.equal(panel.querySelector('select').value,id);assert(!panel.querySelector('button'));
   const slider=panel.querySelector('input[type=range]');assert.equal(slider.value,'1');f.change(slider,'0');await tick();await tick();
   assert.equal(f.state[A].effort,'low');assert.equal(f.calls.filter(call=>call.body.action==='configure').length,1);assert.equal(picker.textContent,'6.3 Astra Low');
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   await f.api.intercept('/goal');await f.click('Chỉnh sửa');const dialog=f.d.querySelectorAll('dialog')[1],objective=dialog.querySelector('textarea');dialog.getBoundingClientRect=()=>({left:20,right:320,top:20,bottom:500});objective.value='Retain backdrop draft';objective.dispatchEvent(new f.w.Event('input',{bubbles:true}));pointer(f,objective,'pointerdown',50,100);pointer(f,dialog,'pointerup',2,2);assert(dialog.open,'drag from inside to backdrop never dismisses');pointer(f,dialog,'pointerdown',60,60);pointer(f,dialog,'pointerup',60,60);assert(dialog.open,'padding inside dialog is not backdrop');pointer(f,dialog,'pointerdown',2,2);pointer(f,dialog,'pointerup',2,2);assert(!dialog.open);assert.equal(f.d.activeElement,f.find('Mục tiêu'));await f.api.intercept('/goal');assert.equal(objective.value,'Retain backdrop draft');assert(!objective.closest('form').hidden);assert.equal(f.calls.filter(call=>call.route.endsWith('/action')).length,0);dialog.dispatchEvent(new f.w.Event('cancel',{cancelable:true}));assert(!dialog.open);
   await f.click('Ngữ cảnh');const context=f.d.querySelector('dialog');context.getBoundingClientRect=()=>({left:20,right:320,top:20,bottom:500});pointer(f,context,'pointerdown',2,2);pointer(f,context,'pointerup',2,2);assert(!context.open);assert.equal(f.d.activeElement,f.find('Ngữ cảnh'));
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   const{api,d,calls,find,change}=f,composer=d.getElementById('composer');composer.value='Keep unsent draft';composer.focus();composer.setSelectionRange(2,8);
   assert.equal(calls.length,2);assert(calls.every(call=>Object.keys(call.body).join()==='thread_id'));assert.equal(await api.intercept('ordinary text'),false);assert.equal(calls.length,2);assert(find('Áp dụng').hidden);assert(d.querySelector('.cc-notice').hidden);assert(!find('Làm mới'),'manual refresh is absent');assert(find('Ngữ cảnh').querySelector('.cc-ring'));assert(find('Ngữ cảnh').title.includes('20.0%'));assert(!find('Mục tiêu').closest('[hidden]'));assert(find('Mục tiêu').closest('.cc-composer-tools'));
   const model=d.querySelector('select[aria-label="Model"]'),effort=d.querySelector('select[aria-label="Mức suy luận"]');assert.equal(model.value,'native-a');assert.deepEqual([...effort.options].map(option=>option.value),['','low','high']);
   change(model,'native-b');assert.deepEqual([...effort.options].map(option=>option.value),['','low','max']);assert(find('Áp dụng').disabled);change(effort,'max');await f.click('Áp dụng');
   const configure=calls.find(call=>call.body.action==='configure').body;assert.equal(configure.thread_id,A);assert.equal(configure.epoch,'native-owner-1');assert.equal(configure.user_action,true);assert.match(configure.operation_id,/^[0-9a-f-]{36}$/);assert.equal(configure.model,'native-b');assert.equal(configure.effort,'max');assert.equal(composer.value,'Keep unsent draft');
   await f.click('Ngữ cảnh');const context=d.querySelector('dialog');assert(context.open);assert(context.textContent.includes('20.0%'));assert(context.textContent.includes('90.000'));assert(context.textContent.includes('không phải lượng ngữ cảnh'));context.dispatchEvent(new f.w.KeyboardEvent('keydown',{key:'Escape',bubbles:true}));assert(!context.open);assert.equal(d.activeElement,find('Ngữ cảnh'));
   f.state[A].observed.token_usage={total:{totalTokens:700000}};await f.api.refresh();await f.click('Ngữ cảnh');assert(context.textContent.includes('Tỷ lệ ngữ cảnh: Chưa xác định'));assert(!context.textContent.includes('%'));assert(context.textContent.includes('700.000'));context.dispatchEvent(new f.w.KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
   assert.equal(await api.intercept('/goal'),true);const goalDialog=d.querySelectorAll('dialog')[1],objective=goalDialog.querySelector('textarea');assert(goalDialog.open);await f.click('Chỉnh sửa');objective.value='Unsent edited objective';objective.dispatchEvent(new f.w.Event('input',{bubbles:true}));objective.focus();objective.setSelectionRange(3,9);const before=calls.length;await api.select(A);assert.equal(calls.length,before);assert.equal(goalDialog.querySelector('textarea'),objective);assert.equal(objective.value,'Unsent edited objective');assert.equal(d.activeElement,objective);assert.equal(objective.selectionStart,3);
   await f.click('Tạm dừng');const pause=calls.filter(call=>call.body.action==='goal_set').at(-1).body;assert.deepEqual(Object.keys(pause).sort(),['action','epoch','operation_id','status','thread_id','user_action']);assert.equal(pause.status,'paused');assert.equal(f.state[A].goal.tokensUsed,17);assert.equal(objective.value,'Unsent edited objective','status actions preserve unsaved goal draft');assert(!objective.closest('form').hidden);await f.click('Tiếp tục');assert.equal(f.state[A].goal.status,'active');await f.click('Hoàn thành');assert.equal(f.state[A].goal.status,'complete');
   await f.click('Xóa mục tiêu');assert(!goalDialog.querySelector('.cc-delete-confirm').hidden);const actionCount=calls.filter(call=>call.route.endsWith('/action')).length;assert.equal(calls.filter(call=>call.body.action==='goal_clear').length,0);await f.click('Giữ mục tiêu');assert.equal(calls.filter(call=>call.route.endsWith('/action')).length,actionCount);await f.click('Xóa mục tiêu');await f.click('Xác nhận xóa');assert.equal(f.state[A].goal,null);
   assert.equal(await api.intercept('/goal New selected objective'),true);assert.equal(f.state[A].goal.objective,'New selected objective');assert.equal(f.state[A].goal.status,'active');assert.equal(await api.intercept('/compact'),true);assert(d.querySelector('.cc-receipt').textContent.includes('chưa xác nhận hoàn tất'));assert.equal(composer.value,'Keep unsent draft');
   const sent=calls.filter(call=>call.route.endsWith('/action')).length;await assert.rejects(api.intercept('/unknown dangerous'),/chưa được hỗ trợ/);assert(!d.querySelector('.cc-notice').hidden,'command errors remain visibly explained after an idle-ready state');await assert.rejects(api.intercept('/compact extra'),/không nhận/);assert.equal(calls.filter(call=>call.route.endsWith('/action')).length,sent,'unsupported commands may read registry but never invoke an action or normal chat');
   assert(!d.querySelector('details.cc-commands,.cc-command-menu,[aria-label="Lệnh /"]'));assert.equal(d.querySelectorAll('.cc-picker-button').length,1);assert.equal(d.querySelectorAll('#composer form').length,0);
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   const clock=fakeClock(f);compactReceipt(f);await f.api.intercept('/compact');assert.equal(clock.timers.size,1);await f.api.intercept('/goal');await f.click('Chỉnh sửa');const objective=f.d.querySelector('.cc-goal-form textarea'),modelOption=f.d.querySelector('select[aria-label="Model"]').options[1];objective.value='Watch must preserve this draft';objective.dispatchEvent(new f.w.Event('input',{bubbles:true}));objective.focus();objective.setSelectionRange(2,7);const before=f.calls.length,models=f.calls.filter(call=>call.route.endsWith('/models')).length;assert.equal(await clock.step(),1000);assert.equal(f.calls.length,before+1);assert(f.calls.at(-1).route.endsWith('/read'));assert.equal(f.calls.filter(call=>call.route.endsWith('/models')).length,models);assert.equal(f.d.querySelector('select[aria-label="Model"]').options[1],modelOption,'watch never rebuilds model options');assert.equal(f.d.activeElement,objective);assert.equal(objective.selectionStart,2);assert.equal(objective.value,'Watch must preserve this draft');
   f.state[A].observed.compaction={state:'completed',turn_id:'late-completion',sequence:1,source:'native_notification'};assert.equal(await clock.step(),2000);assert.equal(clock.timers.size,0);assert(f.d.querySelector('.cc-receipt').textContent.includes('đã thu gọn'));assert.equal(f.calls.filter(call=>call.route.endsWith('/action')).length,1,'completion watch never repeats compact');
  }finally{f.close();}
 }
 for(const stop of['disable','select','hidden','dispose']){
  const f=await fixture();try{const clock=fakeClock(f);compactReceipt(f);await f.api.intercept('/compact');assert.equal(clock.timers.size,1);if(stop==='disable')f.api.setEnabled(false);if(stop==='select')await f.select(B);if(stop==='hidden'){Object.defineProperty(f.d,'visibilityState',{configurable:true,value:'hidden'});f.d.dispatchEvent(new f.w.Event('visibilitychange'));}if(stop==='dispose')f.api.dispose();assert.equal(clock.timers.size,0,'watch cancels on '+stop);const before=f.calls.length;await tick();assert.equal(f.calls.length,before,'no hidden/closed watch reads after '+stop);}finally{f.close();}
 }
 {
  const f=await fixture();try{const clock=fakeClock(f);compactReceipt(f);await f.api.intercept('/compact');let ticks=0;while(clock.timers.size){await clock.step();assert(++ticks<=21);}assert.equal(clock.now,60000);assert(f.d.querySelector('.cc-receipt').textContent.includes('chưa xác nhận hoàn tất'));assert.equal(f.calls.filter(call=>call.route.endsWith('/action')).length,1);assert.equal(f.calls.filter(call=>call.route.endsWith('/models')).length,2,'watch budget uses read only');}finally{f.close();}
 }
 {
  const f=await fixture();try{
   f.state[A].observed.compaction={state:'completed',turn_id:'old-turn',sequence:4,source:'native_notification'};await f.api.refresh();f.setHook(async(route,body)=>{if(route.endsWith('/action'))return{thread_id:body.thread_id,epoch:body.epoch,operation_id:body.operation_id,state:'accepted',compaction_baseline:4};});await f.api.intercept('/compact');assert(f.d.querySelector('.cc-receipt').textContent.includes('chưa xác nhận hoàn tất'),'existing completion before reservation does not complete a new request');
   f.state[A].observed.compaction={state:'completed',turn_id:'new-chat-compaction',sequence:5,source:'native_notification'};f.state[A].observed.token_usage.last.inputTokens=333;const before=f.calls.length;await f.click('Ngữ cảnh');assert.equal(f.calls.length,before+2,'opening context performs a fresh native read');assert(f.d.querySelector('dialog').textContent.includes('33.3%'));assert(f.d.querySelector('.cc-receipt').textContent.includes('Codex đã thu gọn ngữ cảnh của chat.'));
   // This is a newer native chat event, not attribution to this exact write UUID.
   await f.api.intercept('/goal');await f.click('Chỉnh sửa');const dialog=f.d.querySelectorAll('dialog')[1],input=dialog.querySelector('textarea');input.value='Retain unsent modal draft';input.dispatchEvent(new f.w.Event('input',{bubbles:true}));dialog.dispatchEvent(new f.w.KeyboardEvent('keydown',{key:'Escape',bubbles:true}));f.state[A].goal.objective='Updated externally';const reads=f.calls.length;await f.api.intercept('/goal');assert.equal(f.calls.length,reads+2);assert.equal(dialog.querySelector('textarea'),input);assert.equal(input.value,'Retain unsent modal draft');assert(dialog.querySelector('.cc-goal-summary').textContent.includes('Updated externally'));
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   f.setHook(async(route,body)=>{if(route.endsWith('/action')){f.state[A].epoch='new-owner';f.state[A].observed.compaction={state:'completed',turn_id:'new-epoch-event',sequence:20,source:'native_notification'};return{thread_id:body.thread_id,epoch:body.epoch,operation_id:body.operation_id,state:'accepted',compaction_baseline:0};}});await f.api.intercept('/compact');assert(f.d.querySelector('.cc-receipt').textContent.includes('chưa xác nhận hoàn tất'),'a new owner cannot complete an old-owner reservation');
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   f.state[A].observed.settings={model:'native-a',effort:'low'};await f.api.refresh();const model=f.d.querySelector('select[aria-label="Model"]'),effort=f.d.querySelector('select[aria-label="Mức suy luận"]');f.change(model,'native-b');f.change(effort,'max');await f.click('Áp dụng');assert.equal(model.value,'native-b','fresh native model readback wins over an older settings notification');assert.equal(effort.value,'max');
   await f.api.intercept('/goal');await f.click('Chỉnh sửa');const form=f.d.querySelector('.cc-goal-form'),objective=form.querySelector('textarea');objective.value='Keep accepted edit if readback fails';objective.dispatchEvent(new f.w.Event('input',{bubbles:true}));let sent=false;f.setHook(async(route)=>{if(route.endsWith('/action'))sent=true;else if(sent&&route.endsWith('/read'))throw new Error('Readback unavailable');});form.dispatchEvent(new f.w.Event('submit',{bubbles:true,cancelable:true}));await tick();await tick();assert.equal(f.state[A].goal.objective,'Keep accepted edit if readback fails');assert.equal(objective.value,'Keep accepted edit if readback fails','accepted native edit must remain in the form after failed readback');assert(!form.hidden);assert(f.d.querySelector('.cc-receipt').textContent.includes('chấp nhận'));assert(f.d.querySelector('.cc-notice').textContent.includes('Readback unavailable'));
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   let release;f.setHook(async(route,body)=>{if(body.thread_id===B&&route.endsWith('/read'))return new Promise(resolve=>release=()=>resolve(clone(f.state[B])));});const pending=f.select(B);await tick();await f.select(A);release();await pending;assert.equal(f.d.querySelector('select[aria-label="Model"]').value,'native-a','stale selected-thread reads are fenced');
   let finish;f.setHook(async(route,body)=>{if(route.endsWith('/action'))return new Promise(resolve=>finish=()=>resolve({thread_id:body.thread_id,epoch:body.epoch,operation_id:body.operation_id,state:'accepted'}));});const action=f.api.intercept('/compact');await tick();await f.select(B);finish();await assert.rejects(action,/Chat đã thay đổi/);assert.equal(f.calls.filter(call=>call.route.endsWith('/action')).length,1);
   f.setHook(null);const before=f.calls.length;f.api.setEnabled(false);await f.select(A);assert.equal(f.calls.length,before);assert(f.d.querySelector('.cockdex-chat-controls').hidden);f.api.setEnabled(true);await tick();await tick();assert.equal(f.calls.length,before+2);
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   f.setHook(async(route)=>{if(route.endsWith('/action'))throw new TypeError('Response lost');});await assert.rejects(f.api.intercept('/compact'),/Response lost/);const action=f.calls.find(call=>call.route.endsWith('/action'));assert(f.d.querySelector('.cc-receipt').textContent.includes(action.body.operation_id));assert(f.d.querySelector('.cc-receipt').textContent.includes('không tự gửi lại'));await assert.rejects(f.api.intercept('/compact'),/không gửi lại/);await f.api.refresh();await assert.rejects(f.api.intercept('/goal Retry'),/không gửi lại/);assert.equal(f.calls.filter(call=>call.route.endsWith('/action')).length,1);assert.equal(await f.api.intercept('normal chat still works'),false);
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   f.setHook(async()=>{const error=new Error('Endpoint unavailable');error.status=503;throw error;});await f.api.refresh();assert(f.d.querySelector('.cc-notice').textContent.includes('vẫn có thể gửi tin nhắn'));assert.equal(await f.api.intercept('normal draft'),false);await assert.rejects(f.api.intercept('/compact'),/chưa sẵn sàng/);await f.api.intercept('/goal');assert(f.d.querySelector('.cc-goal-summary').textContent.includes('Chưa đọc được'));assert(f.find('Áp dụng').disabled);
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   await f.api.intercept('/goal');await f.click('Chỉnh sửa');const form=f.d.querySelector('.cc-goal-form'),objective=form.querySelector('textarea'),budget=form.querySelector('input');objective.value='Exact changed goal';objective.dispatchEvent(new f.w.Event('input',{bubbles:true}));budget.value='2500';budget.dispatchEvent(new f.w.Event('input',{bubbles:true}));form.dispatchEvent(new f.w.Event('submit',{bubbles:true,cancelable:true}));await tick();await tick();const body=f.calls.filter(call=>call.body.action==='goal_set').at(-1).body;assert.equal(body.objective,'Exact changed goal');assert.equal(body.token_budget,2500);assert(!('status'in body),'editing a goal does not silently resume it');assert.equal(f.state[A].goal.tokensUsed,17);
   await f.click('Chỉnh sửa');objective.value='';objective.dispatchEvent(new f.w.Event('input',{bubbles:true}));const before=f.calls.length;form.dispatchEvent(new f.w.Event('submit',{bubbles:true,cancelable:true}));await tick();assert.equal(f.calls.length,before);assert.equal(objective.value,'','validation preserves invalid draft for correction');
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   f.state[A].status={type:'active'};await f.api.refresh();await assert.rejects(f.api.intercept('/compact'),/Chờ lượt/);assert.equal(f.calls.filter(call=>call.route.endsWith('/action')).length,0);const model=f.d.querySelector('select[aria-label="Model"]'),effort=f.d.querySelector('select[aria-label="Mức suy luận"]');assert(!model.disabled&&!effort.disabled,'native settings for future turns are available during an active turn');f.change(model,'native-b');f.change(effort,'max');await f.click('Áp dụng');assert.equal(f.state[A].model,'native-b');assert.equal(f.calls.filter(call=>call.body.action==='configure').length,1);assert.equal(f.calls.filter(call=>call.body.action==='compact').length,0);assert.equal(f.d.querySelector('.cc-notice').textContent,'','running status must not add a permanent toolbar notice');
   f.state[A].status={type:'idle'};await f.api.refresh();f.setHook(async(route,body)=>{if(route.endsWith('/action'))return{thread_id:B,epoch:body.epoch,operation_id:body.operation_id,state:'accepted'};});await assert.rejects(f.api.intercept('/compact'),/không khớp/);assert(f.d.querySelector('.cc-receipt').textContent.includes('Chưa xác nhận'));
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   let release,hold=false;f.setHook(async(route,body)=>{if(route.endsWith('/action')){hold=true;return{thread_id:body.thread_id,epoch:body.epoch,operation_id:body.operation_id,state:'accepted'};}if(hold&&route.endsWith('/read')&&body.thread_id===A)return new Promise(resolve=>release=()=>resolve(clone(f.state[A])));});const compact=f.api.intercept('/compact');await tick();await f.select(B);release();await assert.rejects(compact,/Chat đã thay đổi/);
  }finally{f.close();}
 }
 {
  const f=await fixture();try{
   f.setHook(async(route,body)=>{if(route.endsWith('/action'))return{thread_id:body.thread_id,epoch:body.epoch,operation_id:body.operation_id,state:'rejected',error:'Native rejected'};});await assert.rejects(f.api.intercept('/compact'),/Native rejected/);await assert.rejects(f.api.intercept('/compact'),/Native rejected/);const actions=f.calls.filter(call=>call.route.endsWith('/action'));assert.equal(actions.length,2,'only a fresh explicit user action retries a definitive rejection');assert.notEqual(actions[0].body.operation_id,actions[1].body.operation_id);
  }finally{f.close();}
 }
 console.log('PASS native chat-controls UI: dynamic catalog/effort; exact human/epoch/UUID actions; last-input/window vs lifetime; stable goal draft/dialog; pause/resume/complete/delete; slash interception; no unsupported fallthrough; stale read/action fences; hidden lifecycle; uncertain receipt/no retry; unavailable normal chat and active guard');
})().catch(error=>{console.error(error);process.exitCode=1;});
