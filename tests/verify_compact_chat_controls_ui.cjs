const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(path.join(__dirname,'../app/chat-controls.js'),'utf8');
const A='00000000-0000-0000-0000-000000000035',tick=()=>new Promise(resolve=>setTimeout(resolve,0));
async function fixture(unavailable=false){
 const dom=new JSDOM('<div id="host"></div><textarea id="composer">KEEP UNSENT DRAFT</textarea>',{url:'http://fixture.invalid',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window,d=w.document;
 w.eval(source);const calls=[],model='gpt-6.3-astra-long-real-model-identifier',name='Full catalog name with a long exact deployment description',description='Full detailed high reasoning description from the native catalog';
 const state={thread_id:A,epoch:'synthetic-owner035',status:{type:'idle'},model,effort:'high',observed:{}};
 const catalog=[{model,name,efforts:[{value:'high',description},{value:'low',description:'Lower native reasoning cost'}]}];
 const request=async(route,body)=>{calls.push({route,body:structuredClone(body)});if(unavailable)throw new Error('Native controls unavailable in synthetic fixture');if(route.endsWith('/read'))return structuredClone(state);if(route.endsWith('/models'))return{thread_id:A,epoch:state.epoch,models:structuredClone(catalog)};assert(route.endsWith('/action'));Object.assign(state,{model:body.model,effort:body.effort});return{thread_id:A,epoch:state.epoch,operation_id:body.operation_id,state:'accepted'};};
 const api=w.CockdexChatControls.mount({host:d.getElementById('host'),getThreadId:()=>A,request});await api.select(A);
 return{dom,w,d,api,calls,model,name,description,close(){api.dispose();w.close();}};
}
(async()=>{
 const missing=await fixture(true);try{const buttons=[...missing.d.querySelectorAll('.cc-picker-button')];assert.deepEqual(buttons.map(b=>b.textContent),['Model']);assert(buttons.every(b=>b.disabled));assert(!missing.d.querySelector('.cc-notice').hidden);assert(missing.d.querySelector('.cc-notice').textContent.includes('Bạn vẫn có thể gửi tin nhắn'));}finally{missing.close();}
 const f=await fixture();try{
  const model=f.d.querySelector('.cc-picker-button');assert.equal(f.d.querySelectorAll('.cc-picker-button').length,1);
  assert(model.textContent.includes('High'));assert(model.title.includes(f.name)&&model.title.includes(f.description));
  model.click();await tick();const dialog=[...f.d.querySelectorAll('dialog')].at(-1),select=dialog.querySelector('[name="model"]'),level=dialog.querySelector('[name="effort"]');
  assert(dialog.open);assert.equal(select.value,f.model);assert.equal(level.type,'range');assert.equal(level.getAttribute('aria-valuetext'),'High');assert(!dialog.querySelector('button[type=submit]'));
  level.value='1';level.dispatchEvent(new f.w.Event('input'));assert.equal(level.getAttribute('aria-valuetext'),'Low');assert(dialog.querySelector('.cc-picker-description').textContent.includes('Lower native reasoning cost'));
  assert(!f.calls.some(c=>c.route.endsWith('/action')),'drag only previews');
  level.dispatchEvent(new f.w.Event('change'));await tick();await tick();
  const actions=f.calls.filter(c=>c.route.endsWith('/action'));assert.equal(actions.length,1);assert.equal(actions[0].body.action,'configure');assert.equal(actions[0].body.model,f.model);assert.equal(actions[0].body.effort,'low');assert.equal(actions[0].body.thread_id,A);assert.equal(actions[0].body.user_action,true);assert.equal(f.d.getElementById('composer').value,'KEEP UNSENT DRAFT');assert(!dialog.open);assert.equal(f.d.activeElement,model);assert(model.textContent.endsWith("Low"));
 }finally{f.close();}
 console.log('PASS isolated035: concise unavailable labels, full catalog/title/aria/description, exact shared configure flow, focus restoration and picker/composer drafts');
})().catch(error=>{console.error(error);process.exitCode=1;});
