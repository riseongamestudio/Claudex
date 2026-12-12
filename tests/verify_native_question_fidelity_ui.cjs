const fs=require('fs'),path=require('path'),assert=require('assert/strict'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(path.join(__dirname,'../app/control.js'),'utf8');
const thread='00000000-0000-0000-0000-000000000311';
const tick=()=>new Promise(resolve=>setTimeout(resolve,15));
async function fixture(transport,question){
 const dom=new JSDOM('<body><div class="topbar"></div><section id="readonly-detail"></section></body>',{url:'http://127.0.0.1:8777/',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window;
 w.matchMedia=()=>({matches:false});w.HTMLElement.prototype.scrollIntoView=()=>{};
 const posts=[],request={key:'exact-question',thread_id:thread,transport,state:'pending',method:'item/tool/requestUserInput',params:{threadId:thread,turnId:'native-turn',itemId:'native-item',isBlocking:false,questions:[question]}};
 let pending=[request],version=1;
 w.fetch=async(url,options={})=>{
  let data={version,threads:[],pending};
  if(url.endsWith('/status'))data={local:false,authenticated:true,csrf:'fixture'};
  else if(url.includes('external/capabilities'))data={thread_id:thread,transport:'desktop-native',can_send:true};
  else if(options.body){const body=JSON.parse(options.body);posts.push(body);pending=[];version++;data={accepted:true};}
  return{ok:true,json:async()=>data};
 };
 w.eval(source);await tick();const host=w.document.getElementById('readonly-detail');w.monitorControl.embed(host,thread);await tick();
 return{dom,w,host,posts,form:host.querySelector('.control-question')};
}
const base={id:'original-question-id',header:'Deployment',question:'Choose an environment',options:[{label:'Production <literal>',description:'Original production description'},{label:'Staging',description:'Original staging description'}]};
(async()=>{
 for(const flag of [undefined,false]){
  const question={...base,...(flag===undefined?{}:{isOther:flag})},client=await fixture('desktop-relay',question);
  try{
   const {form,posts}=client;assert(form);assert(!form.querySelector('.control-question-other'),'Native isOther false/default false must not invent an Other option');
   assert.deepEqual([...form.querySelectorAll('input[type=radio]')].map(input=>input.value),base.options.map(option=>option.label));
   assert(form.textContent.includes(base.options[0].description));assert(!form.querySelector('literal'));assert(form.querySelector('textarea').hidden);
   assert(form.querySelector('legend').textContent.includes('Deployment'),'Original short header remains available alongside the question');
   form.querySelector('input[type=radio]').click();form.querySelector('.control-primary').click();await tick();
   assert.deepEqual(posts[0].response,{answers:{'original-question-id':{answers:['Production <literal>']}}});
  }finally{client.dom.window.close();}
 }
 const custom=await fixture('desktop-relay',{...base,isOther:true,isSecret:true});
 try{
  const {form,posts}=custom;assert(form.querySelector('.control-question-other'));form.querySelector('.control-question-other').click();
  const input=form.querySelector('input[type=password]');assert(input&&!input.hidden);assert.equal(input.autocomplete,'off');
  input.value='Exact synthetic custom answer';form.querySelector('.control-primary').click();await tick();
  assert.deepEqual(posts[0].response,{answers:{'original-question-id':{answers:['Exact synthetic custom answer']}}});
 }finally{custom.dom.window.close();}
 for(const transport of ['desktop-async-relay','cockdex-human-input']){
  const client=await fixture(transport,{...base,header:undefined});
  try{assert(client.form.querySelector('.control-question-other'),'Async legacy question transports retain their supported free-text answer');}
  finally{client.dom.window.close();}
 }
 for(const options of [null,[]]){
  const client=await fixture('desktop-relay',{...base,isOther:false,options});
  try{assert(!client.form.querySelector('.control-question-other'));assert(!client.form.querySelector('textarea').hidden,'No offered options means a direct text question');}
  finally{client.dom.window.close();}
 }
 const spaced=await fixture('desktop-async-relay',{...base,options:null});
 try{
  const input=spaced.form.querySelector('textarea');input.value='  Exact free text\n第二行\t ';
  spaced.form.querySelector('.control-primary').click();await tick();
  assert.equal(spaced.posts[0].response.answers[base.id].answers[0],input.value,'Native free text was trimmed');
 }finally{spaced.dom.window.close();}
 for(const value of ['', '   ']){
  const empty=await fixture('desktop-async-relay',{...base,options:[{label:value},{label:'Another choice'}]});
  try{
   const radio=empty.form.querySelector('input[type=radio]');assert(radio.getAttribute('aria-label'));
   radio.click();empty.form.querySelector('.control-primary').click();await tick();
   assert.equal(empty.posts[0].response.answers[base.id].answers[0],value,'Explicit selected native value was rejected or normalized');
  }finally{empty.dom.window.close();}
 }
 const opaque=await fixture('desktop-relay',{...base,id:'__proto__'});
 try{
  opaque.form.querySelector('input[type=radio]').click();opaque.form.querySelector('.control-primary').click();await tick();
  assert(Object.hasOwn(opaque.posts[0].response.answers,'__proto__'),'Opaque native question ID was lost through object prototype semantics');
  assert.deepEqual(opaque.posts[0].response.answers.__proto__,{answers:[base.options[0].label]});
 }finally{opaque.dom.window.close();}
 console.log('PASS native question fidelity: native false/default Other gate, exact labels/descriptions/header/IDs, true Other, secret input and independent async/free-text routes');
})().catch(error=>{console.error(error);process.exitCode=1;});
