const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8'),id='00000000-0000-0000-0000-000000000001',tick=()=>new Promise(resolve=>setTimeout(resolve,0));
(async()=>{
 const dom=new JSDOM(html,{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window;
 try{
  w.scrollTo=()=>{};w.matchMedia=()=>({matches:false});w.eval('startMonitor=function(){};window.CommandQA={renderActivityCall,renderGroup};');
  const requests=[];w.fetch=async url=>{requests.push(new URL(url,w.location));return{ok:true,json:async()=>({call:{kind:'activity',action:'image',call_id:'image-call',sequence:1,done:true,pending:false,text:'Exact viewed image command',output:'Image displayed',call_image_count:1}})};};
  const mount=unit=>{const node=w.CommandQA.renderActivityCall(unit,id,'detail');w.document.body.append(node);return node;};
  for(const action of ['run','edit','create','delete','image','process','web','wait','tool','result','unknown']){
   const row=mount({action,sequence:action,done:true,text:'command'});assert.equal(row.querySelectorAll(':scope>summary .activity-icon svg').length,1);assert.equal(row.querySelector('svg').getAttribute('aria-hidden'),'true');assert.equal(row.querySelector('svg').getAttribute('stroke-width'),'1.6');row.remove();
  }
  const group=w.CommandQA.renderGroup({kind:'group',sequence:5,count:2,command_count:2,calls:[]},id,'detail');assert(group.querySelector(':scope>summary .activity-icon svg'));
  const lazy=mount({action:'image',call_id:'image-call',sequence:1,lazy:true,done:true});assert.equal(requests.length,0);assert.equal(lazy.querySelectorAll('img').length,0,'collapsed command never loads images');
  lazy.open=true;lazy.dispatchEvent(new w.Event('toggle'));await tick();assert.equal(requests.length,1);assert.equal(requests[0].pathname,'/api/session');
  const image=lazy.querySelector('.call-images img'),button=image.closest('button');assert(image);const imageURL=new URL(image.src);
  assert.equal(imageURL.pathname,'/api/control/call-image');assert.equal(imageURL.searchParams.get('id'),id);assert.equal(imageURL.searchParams.get('call_id'),'image-call');assert.equal(imageURL.searchParams.get('image'),'0');assert(!imageURL.searchParams.has('path'));
  assert.equal(button.disabled,true);assert.equal(button.getAttribute('aria-busy'),'true');image.dispatchEvent(new w.Event('load'));assert.equal(button.disabled,false);assert.equal(button.getAttribute('aria-busy'),'false');
  w.HTMLDialogElement.prototype.showModal=function(){this.open=true;};w.HTMLDialogElement.prototype.close=function(){this.open=false;};button.click();assert(w.document.querySelector('.chat-image-viewer').open,'image opens the shared zoom viewer');
  lazy.open=false;lazy.dispatchEvent(new w.Event('toggle'));lazy.open=true;lazy.dispatchEvent(new w.Event('toggle'));await tick();assert.equal(requests.length,1,'reopening a loaded command does not refetch');assert.equal(lazy.querySelectorAll('.call-images img').length,1);
  const many=mount({action:'image',call_id:'many-images',sequence:3,done:true,text:'many originals',call_image_count:101});assert(!many.querySelector('img'));many.open=true;many.dispatchEvent(new w.Event('toggle'));assert.equal(many.querySelectorAll('.call-images img').length,101);assert.equal(new URL(many.querySelectorAll('.call-images img')[100].src).searchParams.get('image'),'100');
  const failed=mount({action:'image',call_id:'bad-call',sequence:2,done:true,text:'view',call_image_count:1});assert(!failed.querySelector('img'));failed.open=true;failed.dispatchEvent(new w.Event('toggle'));const bad=failed.querySelector('img');assert(bad);bad.dispatchEvent(new w.Event('error'));assert(failed.textContent.includes('Ảnh trong lệnh không còn tải được'));assert(!failed.textContent.includes('Đang tải ảnh'));
  console.log('PASS command image UI: all action SVGs, lazy expand/reopen, all 101 original images, call-bound image URL, busy/error state and shared zoom viewer');
 }finally{dom.window.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
