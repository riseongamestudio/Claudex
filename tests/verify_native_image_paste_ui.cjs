const fs=require('fs'),path=require('path'),assert=require('assert/strict'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(path.join(__dirname,'../app/control.js'),'utf8');
const one='00000000-0000-0000-0000-000000000721',two='00000000-0000-0000-0000-000000000722';
const nonce='00000000-0000-4000-8000-000000000723';
const image='data:image/jpeg;base64,/9j/cGFzdGU=',tick=()=>new Promise(r=>setTimeout(r,20));
async function fixture(){
 const dom=new JSDOM('<body><section id="host"></section></body>',{url:'http://127.0.0.1:8765/',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window,posts=[],decodes=[];
 w.matchMedia=()=>({matches:false});w.HTMLElement.prototype.scrollIntoView=()=>{};
 w.FileReader=class{readAsDataURL(file){this.result=image;this.onload();}};
 w.Image=class{naturalWidth=8;naturalHeight=8;set src(value){decodes.push(()=>this.onload());}};
 w.HTMLCanvasElement.prototype.getContext=()=>({drawImage(){}});w.HTMLCanvasElement.prototype.toDataURL=()=>image;
 w.fetch=async(url,options={})=>{let data={version:1,threads:[{id:one,status:'idle',messages:[]},{id:two,status:'idle',messages:[]}],pending:[]};if(url.endsWith('/status'))data={local:false,authenticated:true,csrf:'fixture'};if(options.body){posts.push(JSON.parse(options.body));data={accepted:true};}return{ok:true,json:async()=>data};};
 w.eval(source);await tick();w.monitorControl.embed(w.document.getElementById('host'),one);await tick();
 const input=w.document.querySelector('.control-composer textarea'),send=w.document.querySelector('[aria-label="Gửi tin nhắn"]'),api=w.CockdexNativeAttachments;
 input.focus();input.value='Keep this draft';input.dispatchEvent(new w.Event('input',{bubbles:true}));
 return{w,dom,api,input,send,posts,decodes,close:()=>dom.window.close()};
}
function start(f,rows=[{name:'clipboard.png',type:'image/png',size:4}]){assert.equal(f.api.preparePaste(nonce),true);assert.equal(f.api.beginPaste(nonce,rows),true);}
(async()=>{
 let f=await fixture();try{
  const pointer=new f.w.MouseEvent('pointerdown',{button:0,cancelable:true});f.w.document.querySelector('.control-attach').dispatchEvent(pointer);assert.equal(pointer.defaultPrevented,true,'Attachment pointerdown preserves textarea focus/IME until click');assert.equal(f.w.document.activeElement,f.input);const sendPointer=new f.w.MouseEvent('pointerdown',{button:0,cancelable:true});f.send.dispatchEvent(sendPointer);assert.equal(sendPointer.defaultPrevented,true,'Send pointerdown preserves IME until submit');assert.equal(f.w.document.activeElement,f.input);assert.equal(f.api.preparePaste('invalid'),false);f.input.blur();assert.equal(f.api.preparePaste(nonce),false);f.input.focus();
  start(f);assert.equal(f.send.disabled,true);assert(f.w.document.body.textContent.includes('Đang chuẩn bị ảnh'));
  f.w.document.querySelector('form.control-composer').dispatchEvent(new f.w.Event('submit',{cancelable:true}));await tick();assert.equal(f.posts.length,0,'Pending native bytes cannot send text early');
  assert.equal(f.api.preparePaste(nonce),false,'Only one operation');assert.equal(f.api.appendPaste(nonce,0,'AQIDBA=='),true);assert.equal(f.api.finishPaste(nonce),true);
  assert.equal(f.send.disabled,true,'Image decode remains busy after native transfer ends');assert.equal(f.input.value,'Keep this draft');
  f.decodes.shift()();await tick();assert.equal(f.send.disabled,false);assert.equal(f.w.document.querySelectorAll('.control-attachment img').length,1);assert.equal(f.posts.length,0,'Paste never sends automatically');
  const doc=f.w.document,thumb=doc.querySelector('.control-attachment img'),remove=doc.querySelector('.control-attachment-remove');
  let opens=0;f.w.openChatImage=()=>opens++;f.input.focus();
  function touch(target,type,x=12){
   const point={identifier:4,clientX:x,clientY:8};
   const event=new f.w.Event(type,{bubbles:true,cancelable:true});
   Object.assign(event,{touches:type==='touchend'?[]:[point],changedTouches:[point]});
   target.dispatchEvent(event);return event.defaultPrevented;
  }
  touch(thumb,'touchstart');touch(thumb,'touchmove',45);touch(thumb,'touchend');assert.equal(opens,0);
  touch(thumb,'touchstart');touch(thumb,'touchcancel');touch(thumb,'touchend');assert.equal(opens,0);
  touch(thumb,'touchstart');assert(touch(thumb,'touchend'));assert.equal(opens,1);
  touch(remove,'touchstart');assert(touch(remove,'touchend'));assert.equal(thumb.isConnected,false);
  assert.equal(doc.activeElement,f.input);assert.equal(f.posts.length,0);
 }finally{f.close();}
 f=await fixture();try{
  const rows=Array.from({length:7},(_,index)=>({name:'clipboard-'+index+'.png',type:'image/png',size:4}));start(f,rows);for(let index=0;index<rows.length;index++)assert.equal(f.api.appendPaste(nonce,index,'AQIDBA=='),true);assert.equal(f.api.finishPaste(nonce),true);
  for(let index=0;index<rows.length;index++){assert.equal(f.decodes.length,1);f.decodes.shift()();await tick();}
  assert.equal(f.w.document.querySelectorAll('.control-attachment img').length,7,'Native paste keeps every image above the former4-image count cap');assert.equal(f.send.disabled,false);assert.equal(f.input.value,'Keep this draft');assert.equal(f.posts.length,0);
 }finally{f.close();}
 for(const bad of [[],[{name:'../bad.png',type:'image/png',size:4}],[{name:'bad.txt',type:'text/plain',size:4}],[{name:'huge.png',type:'image/png',size:20971521}],[{name:'a.png',type:'image/png',size:15000000},{name:'b.png',type:'image/png',size:15000000}]]){
  f=await fixture();try{assert.equal(f.api.preparePaste(nonce),true);assert.equal(f.api.beginPaste(nonce,bad),false);assert.equal(f.send.disabled,false);assert.equal(f.api.finishPaste(nonce),false);}finally{f.close();}
 }
 for(const [index,chunk] of [[1,'AQIDBA=='],[0,'AQIDBAUG'],[0,'!!!!'],[0,'A'.repeat(65540)]]){
  f=await fixture();try{start(f);assert.equal(f.api.appendPaste(nonce,index,chunk),false);assert.equal(f.api.finishPaste(nonce),false);assert.equal(f.send.disabled,false);}finally{f.close();}
 }
 f=await fixture();try{start(f);f.w.monitorControl.embed(f.w.document.getElementById('host'),two);await tick();f.input.focus();assert.equal(f.api.appendPaste(nonce,0,'AQIDBA=='),false);assert.equal(f.w.document.querySelectorAll('.control-attachment img').length,0);assert.equal(f.posts.length,0);}finally{f.close();}
 f=await fixture();try{start(f);f.w.Date.now=()=>Date.now()+16000;assert.equal(f.api.finishPaste(nonce),false);assert.equal(f.send.disabled,false);}finally{f.close();}
 f=await fixture();try{start(f);assert.equal(f.api.cancelPaste(),false);assert.equal(f.api.cancelPaste(''),false);assert.equal(f.api.cancelPaste('00000000-0000-4000-8000-000000000724'),false);assert.equal(f.send.disabled,true);assert.equal(f.api.cancelPaste(nonce),true);assert.equal(f.send.disabled,false);}finally{f.close();}
 f=await fixture();try{
  const picker=f.w.document.querySelector('input[aria-label="Chọn ảnh đính kèm"]');picker.click=()=>{};f.w.document.querySelector('.control-attach').click();f.w.monitorControl.embed(f.w.document.getElementById('host'),two);await tick();Object.defineProperty(picker,'files',{value:[new f.w.File(['data'],'old.png',{type:'image/png'})]});await picker.onchange();assert.equal(f.decodes.length,0,'A stale gallery selection cannot attach to another chat');
 }finally{f.close();}
 console.log('PASS native paste: focus, single UUID, bounded types/bytes/chunks, expiry/cancel, selection binding, visible preparation, no early send, stale gallery rejection');
})().catch(error=>{console.error(error);process.exitCode=1;});
