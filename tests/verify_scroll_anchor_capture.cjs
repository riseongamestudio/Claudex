/** Exact production helpers with synthetic geometry; no native layout/timing claim. */
const assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8');
function extract(marker){const start=source.indexOf(marker),body=source.indexOf('{',start);assert(start>=0);let depth=1,end=body+1;while(depth){depth+=(source[end]==='{')-(source[end]==='}');end++;}return source.slice(start,end);}
const code=['function followsEnd(','function questionAnchorBox(','function questionScrollAnchor(','function saveScroll(','function restoreScroll('].map(extract).join('\n');
function fixture(count,{question=false,rects=null}={}){
 const dom=new JSDOM('<!doctype html><body><section class="detail-scroll"><div class="chat-feed"></div></section></body>',{url:'http://fixture/#s=anchor-chat',pretendToBeVisual:true});
 const w=dom.window,d=w.document,scroll=d.querySelector('section'),feed=d.querySelector('.chat-feed');
 let height=count*20,top=0,shift=0,unitReads=0,unitQueries=0;
 const total=()=>height+(question?100:0),box=(start,end)=>({top:start-top,bottom:end-top,left:0,right:360,width:360,height:end-start});
 Object.defineProperties(scroll,{scrollHeight:{get:total},clientHeight:{value:100},scrollTop:{get:()=>top,set:value=>{top=Math.max(0,Math.min(value,Math.max(0,total()-100)));}}});
 scroll.getBoundingClientRect=()=>({top:0,bottom:100,left:0,right:360,width:360,height:100});
 const units=Array.from({length:count},(_,index)=>{const element=d.createElement('article');element.dataset.unitKey='assistant:'+index;element.textContent='History '+index;feed.append(element);element.getBoundingClientRect=()=>{unitReads++;const range=rects?.[index]||[index*20,(index+1)*20];return box(range[0]+shift,range[1]+shift);};return element;});
 const query=scroll.querySelectorAll.bind(scroll);scroll.querySelectorAll=selector=>{if(selector==='[data-unit-key]')unitQueries++;return query(selector);};
 let form,radio;
 if(question){
  const controls=d.createElement('div');controls.className='transcript-controls';controls.innerHTML='<section class="control-request" data-request="q1"><div class="control-request-body"><fieldset><label class="control-option"><input type="radio" checked>Keep choice</label></fieldset></div></section>';scroll.append(controls);
  form=controls.firstChild;radio=form.querySelector('input');radio.getBoundingClientRect=()=>box(height+30,height+50);form.querySelector('fieldset').getBoundingClientRect=()=>box(height,height+100);
 }
 const context=vm.createContext({document:d,location:w.location,getComputedStyle:w.getComputedStyle.bind(w)});vm.runInContext(code,context);
 return{dom,w,d,scroll,feed,units,form,radio,context,reads:()=>({unitReads,unitQueries}),grow(delta,prepend=false){height+=delta;if(prepend)shift+=delta;},close(){dom.window.close();}};
}
const cases=[],measurements=[];
function test(name,count,options,run){const f=fixture(count,options);try{run(f);cases.push(name);}finally{f.close();}}
for(const count of [100,1000,5000])test('end follower '+count+' units',count,{},f=>{
 f.scroll.scrollTop=f.scroll.scrollHeight-f.scroll.clientHeight-10;
 const saved=f.context.saveScroll(f.scroll,false);assert.equal(saved.follow,true);assert.equal(saved.question,null);assert.equal(saved.key,undefined);
 assert.deepEqual(f.reads(),{unitReads:0,unitQueries:0},'bottom-follow capture must not query or measure transcript units');
 f.grow(422);f.context.restoreScroll(f.scroll,saved,false);assert.equal(f.scroll.scrollTop,f.scroll.scrollHeight-f.scroll.clientHeight);
 assert.deepEqual(f.reads(),{unitReads:0,unitQueries:0},'bottom-follow restore has no transcript anchor to scan');assert.equal(f.feed.children.length,count);
 measurements.push({units:count,...f.reads()});
});
test('near-end reading uses exact linear anchor',1000,{},f=>{
 f.scroll.scrollTop=f.scroll.scrollHeight-f.scroll.clientHeight-10;f.scroll._readingHistory=true;
 const saved=f.context.saveScroll(f.scroll,false);assert.equal(saved.follow,false);assert.equal(saved.key,'assistant:994');assert.equal(saved.y,-10);
 assert.deepEqual(f.reads(),{unitReads:996,unitQueries:1},'linear search reaches the first visible near-end unit and measures its top');
 const original=f.scroll.scrollTop;f.grow(422);f.context.restoreScroll(f.scroll,saved,false);assert.equal(f.scroll.scrollTop,original);
});
for(const explicit of [true,false])test('prepend follower keeps anchor '+(explicit?'explicit':'default-compatible'),100,{},f=>{
 f.scroll.scrollTop=f.scroll.scrollHeight-f.scroll.clientHeight-10;
 const original=f.scroll.scrollTop,saved=explicit?f.context.saveScroll(f.scroll,true):f.context.saveScroll(f.scroll);
 assert.equal(saved.follow,true);assert.equal(saved.key,'assistant:94');assert(f.reads().unitReads>0);
 f.grow(400,true);f.context.restoreScroll(f.scroll,saved,true);assert.equal(f.scroll.scrollTop,original+400,'prepend preserves the old visible anchor instead of jumping to bottom');
});
test('nonmonotonic hidden nested overlapping geometry stays linear',5,{rects:[[0,20],[0,0],[100,130],[50,200],[10,250]]},f=>{
 // A hidden earlier unit has a zero rect; a nested overlapping unit appears
 // after the first qualifying unit in DOM order. No geometry sorting is valid.
 f.units[1].hidden=true;f.units[3].append(f.units[4]);f.scroll._readingHistory=true;f.scroll.scrollTop=0;
 const saved=f.context.saveScroll(f.scroll,false);assert.equal(saved.key,'assistant:0');assert.equal(saved.y,0);assert.equal(f.reads().unitReads,2);
 f.units[0].getBoundingClientRect=()=>({top:-50,bottom:-20});
 const next=f.context.saveScroll(f.scroll,false);assert.equal(next.key,'assistant:2');assert.equal(next.y,100);
});
test('focused question position wins even when following end',20,{question:true},f=>{
 f.scroll.scrollTop=f.scroll.scrollHeight-f.scroll.clientHeight-10;f.radio.focus({preventScroll:true});
 const active=f.d.activeElement,y=f.radio.getBoundingClientRect().top,saved=f.context.saveScroll(f.scroll,false);
 assert.equal(saved.follow,true);assert.equal(saved.question.element,f.radio);assert.equal(saved.question.root,f.form);assert(f.reads().unitReads>0,'question restore retains the existing transcript fallback');
 f.grow(422);f.context.restoreScroll(f.scroll,saved,false);assert.equal(f.radio.getBoundingClientRect().top,y);assert.equal(f.d.activeElement,active);assert.equal(f.radio.checked,true);
 assert.notEqual(f.scroll.scrollTop,f.scroll.scrollHeight-f.scroll.clientHeight,'question priority wins over bottom-follow');
});
test('empty feed and missing scroll',0,{},f=>{
 assert.equal(f.context.saveScroll(null,false),null);const saved=f.context.saveScroll(f.scroll,false);assert.equal(saved.follow,true);assert.equal(saved.key,undefined);
 assert.deepEqual(f.reads(),{unitReads:0,unitQueries:0});f.context.restoreScroll(f.scroll,saved,false);assert.equal(f.scroll.scrollTop,0);
 const prepend=f.context.saveScroll(f.scroll,true);assert.equal(prepend.key,undefined);f.grow(200,true);f.context.restoreScroll(f.scroll,prepend,true);assert.equal(f.scroll.scrollTop,100,'empty prepend retains height-delta fallback and normal clamping');
});
console.log('PASS scroll anchor capture: '+cases.length+' cases; '+cases.join('; '));
console.log('Synthetic bottom-follow capture/restore: '+JSON.stringify(measurements));
