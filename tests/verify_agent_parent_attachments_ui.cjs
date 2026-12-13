const fs=require('fs'),path=require('path'),assert=require('assert/strict'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(path.join(__dirname,'../app/control.js'),'utf8');
const parent='00000000-0000-0000-0000-000000000411',child='00000000-0000-0000-0000-000000000412',wrong='00000000-0000-0000-0000-000000000413',upload='00000000-0000-0000-0000-000000000414';
const image='data:image/jpeg;base64,/9j/c3ludGhldGlj',tick=()=>new Promise(resolve=>setTimeout(resolve,20));
async function run(mode='ready'){
 const dom=new JSDOM('<body><div class="topbar"></div><section id="readonly-detail"></section></body>',{url:'http://127.0.0.1:8777/',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window;
 try{
  w.matchMedia=()=>({matches:false});w.HTMLElement.prototype.scrollIntoView=()=>{};
  w.FileReader=class{readAsDataURL(){this.result=image;this.onload();}};
  w.Image=class{naturalWidth=800;naturalHeight=600;set src(value){queueMicrotask(()=>this.onload());}};
  w.HTMLCanvasElement.prototype.getContext=()=>({drawImage(){}});w.HTMLCanvasElement.prototype.toDataURL=()=>image;
  const posts=[],opened=[];w.chatShell={choose:id=>opened.push(id)};
  const route={thread_id:child,target_agent_id:child,transport:'desktop-agent-parent',source:'subagent',can_send:true,can_interrupt:false,can_send_images:mode!=='no-images',can_upload_files:mode!=='no-files',parent_thread_id:mode==='invalid-parent'?'invalid':parent,parent_title:'Owning Main'};
  w.fetch=async(url,options={})=>{
   let data={version:1,threads:[],pending:[]};
   if(url.endsWith('/status'))data={local:false,authenticated:true,csrf:'fixture'};
   else if(url.includes('/external/capabilities'))data=route;
   else if(options.body){const body=JSON.parse(options.body);posts.push({url,body});
    data=url.endsWith('/upload')?{id:upload,name:body.name,size:12}:{accepted:true,transport:'desktop-agent-parent',parent_thread_id:mode==='wrong-receipt'?wrong:parent,target_agent_id:child};}
   return{ok:true,json:async()=>data};
  };
  w.eval(source);await tick();w.monitorControl.embed(w.document.getElementById('readonly-detail'),child);await tick();
  const d=w.document,form=d.querySelector('.control-composer'),input=form.querySelector('textarea');
  assert(form&&d.querySelector('.control-agent-parent-route a').title.includes('Owning Main'));
  assert.equal(form.querySelector('.control-file-attach').disabled,mode==='no-files');
  assert.equal(form.querySelector('.control-attach').disabled,mode==='no-images');
  w.monitorControl.observeThreadState(child,'running');assert(!form.querySelector('.control-stop')&&form.querySelector('[type=submit]').dataset.action!=='stop','No direct child Stop is introduced');
  if(mode==='no-files'||mode==='no-images')return;
  const picker=form.querySelector('input[aria-label="Chọn ảnh đính kèm"]');Object.defineProperty(picker,'files',{configurable:true,value:[{type:'image/jpeg',size:12}]});await picker.onchange();
  const uploader=form.querySelector('input[aria-label="Chọn tệp đính kèm"]');Object.defineProperty(uploader,'files',{configurable:true,value:[{name:'Mixed Case.txt',type:'text/plain',size:12}]});await uploader.onchange();
  const uploadPost=posts.find(post=>post.url.endsWith('/upload'));assert.equal(uploadPost.body.thread_id,child,'Upload remains scoped to the selected child');assert.equal(uploadPost.body.name,'Mixed Case.txt');
  assert.equal(form.querySelectorAll('.control-attachment img').length,1);assert(form.querySelector('.control-file-preview').textContent.includes('Mixed Case.txt'));
  input.value='Literal child request';form.dispatchEvent(new w.Event('submit',{bubbles:true,cancelable:true}));await tick();await tick();
  const writes=posts.filter(post=>post.url.endsWith('/external/action'));
  if(mode==='invalid-parent'){assert.equal(writes.length,0);assert.equal(input.value,'Literal child request');return;}
  assert.equal(writes.length,1);const body=writes[0].body;
  assert.equal(body.thread_id,child);assert.equal(body.transport,'desktop-agent-parent');assert.equal(body.expected_parent_thread_id,parent);assert.equal(body.expected_agent_thread_id,child);
  assert(!('parent_thread_id' in body),'The browser supplies expectations, not routing authority');assert.deepEqual(body.images,[image]);assert.deepEqual(body.attachments,[upload]);
  const bubble=d.querySelector('.control-outgoing');assert(bubble.querySelector('img'));assert(bubble.textContent.includes('Mixed Case.txt'));
  if(mode==='wrong-receipt'){
   assert.equal(bubble.dataset.deliveryState,'uncertain');assert.equal(input.value,'Literal child request');assert(form.querySelector('[type=submit]').disabled);assert(form.querySelector('.control-file-preview'));
   form.dispatchEvent(new w.Event('submit',{bubbles:true,cancelable:true}));await tick();assert.equal(posts.filter(post=>post.url.endsWith('/external/action')).length,1);
  }else{
   assert.equal(bubble.dataset.deliveryState,'routed');assert(bubble.textContent.includes('Đã gửi yêu cầu tới chat cha'));assert(!bubble.textContent.includes('Agent đã nhận'));
   assert.equal(input.value,'');assert.equal(form.querySelectorAll('.control-attachment').length,0);
   w.monitorControl.observeMessages(child,[{kind:'user',sequence:1,text:'Literal child request',image_count:1,attachment_names:['Mixed Case.txt']}]);assert.equal(d.querySelector('.control-outgoing'),bubble,'Child echo cannot erase a parent-only receipt');
   bubble.querySelector('a').click();assert.deepEqual(opened,[parent]);
  }
 }finally{dom.window.close();}
}
(async()=>{for(const mode of ['ready','wrong-receipt','invalid-parent','no-files','no-images'])await run(mode);console.log('PASS parent attachment UI: child-scoped upload, guarded parent image/file send, expected-route assertions, parent-only receipt, no replay, missing caps and direct Stop disabled');})().catch(error=>{console.error(error);process.exitCode=1;});
