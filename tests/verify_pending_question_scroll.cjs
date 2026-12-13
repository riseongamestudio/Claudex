/** Exact production helpers with deterministic geometry; no browser/device layout claim. */
const assert=require('assert/strict'),fs=require('fs'),vm=require('vm'),path=require('path'),{JSDOM}=require('jsdom');
const source=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8');
function extract(marker){const start=source.indexOf(marker),body=source.indexOf('{',start);assert(start>=0);let depth=1,end=body+1;while(depth){depth+=(source[end]==='{')-(source[end]==='}');end++;}return source.slice(start,end);}
const code=['function followsEnd(','function questionAnchorBox(','function questionScrollAnchor(','function saveScroll(','function restoreScroll('].map(extract).join('\n');
function fixture(){
 const dom=new JSDOM('<div class="detail-scroll"><div class="chat-feed"><article data-unit-key="assistant:last">History</article></div><div class="control-timeline transcript-controls"><section class="control-request" data-request="exact-question"><div class="control-request-body">'+Array.from({length:9},(_,i)=>'<fieldset><legend>Question'+(i+1)+'</legend><label class="control-option"><input type="radio" name="q'+i+'" checked>Keep choice</label></fieldset>').join('')+'</div></section></div></div>',{url:'http://fixture/#s=exact-chat',pretendToBeVisual:true});
 const w=dom.window,d=w.document,scroll=d.querySelector('.detail-scroll'),form=d.querySelector('.control-request'),body=d.querySelector('.control-request-body'),radios=[...d.querySelectorAll('input')],sets=[...d.querySelectorAll('fieldset')];let history=1000,top=0;
 const height=()=>history+(form.isConnected&&!form.hidden?(form.classList.contains('collapsed')||body.hidden?48:9*584):0);
 Object.defineProperties(scroll,{scrollHeight:{get:height},clientHeight:{value:600},scrollTop:{get:()=>top,set:v=>{top=Math.max(0,Math.min(v,Math.max(0,height()-600)));}}});
 const box=(start,end)=>({top:start-scroll.scrollTop,bottom:end-scroll.scrollTop,left:0,right:360,width:360,height:end-start});
 scroll.getBoundingClientRect=()=>({top:0,bottom:600,left:0,right:360,height:600,width:360});
 d.querySelector('[data-unit-key]').getBoundingClientRect=()=>box(0,history);
 form.getBoundingClientRect=()=>box(history,height());body.getBoundingClientRect=form.getBoundingClientRect;
 sets.forEach((set,i)=>{set.getBoundingClientRect=()=>box(history+i*584,history+(i+1)*584);set.querySelector('label').getBoundingClientRect=()=>box(history+i*584+70,history+i*584+130);radios[i].getBoundingClientRect=()=>box(history+i*584+80,history+i*584+105);});
 const context=vm.createContext({document:d,location:w.location,getComputedStyle:w.getComputedStyle.bind(w)});vm.runInContext(code,context);
 scroll.scrollTop=history+5*584-20;radios[5].focus({preventScroll:true});
 return{dom,w,d,scroll,form,body,radios,context,grow(delta){history+=delta;scroll.scrollTop=scroll.scrollTop;},close(){dom.window.close();}};
}
const cases=[];
function test(name,run){const f=fixture();try{run(f);cases.push(name);}finally{f.close();}}
test('422px append, 140px shrink, stable nine-question DOM and selected radio',f=>{
 const {context:c,scroll:s,form,radios}=f,radio=radios[5],y=radio.getBoundingClientRect().top,active=f.d.activeElement;
 let saved=c.saveScroll(s);assert.equal(saved.question.element,radio);assert.equal(saved.question.key,'exact-question');
 f.grow(422);c.restoreScroll(s,saved);assert.equal(radio.getBoundingClientRect().top,y);assert.equal(f.d.querySelector('.control-request'),form);assert.equal(f.d.querySelectorAll('input')[5],radio);assert(radios.every(r=>r.checked));assert.equal(f.d.activeElement,active);
 saved=c.saveScroll(s);f.grow(-140);c.restoreScroll(s,saved);assert.equal(radio.getBoundingClientRect().top,y);
 const stable=s.scrollTop;c.restoreScroll(s,c.saveScroll(s));assert.equal(s.scrollTop,stable);
});
test('visible question fallback never uses offscreen focused radio',f=>{
 f.radios[0].focus({preventScroll:true});const saved=f.context.saveScroll(f.scroll);assert(saved.question);assert.notEqual(saved.question.element,f.radios[0]);const y=saved.question.element.getBoundingClientRect().top;f.grow(422);f.context.restoreScroll(f.scroll,saved);assert.equal(saved.question.element.getBoundingClientRect().top,y);
});
for(const mode of ['removed','replaced-same-key','changed-key','collapsed','hidden'])test(mode+' discards interaction anchor and uses legacy fallback',f=>{
 const saved=f.context.saveScroll(f.scroll);if(mode==='removed')f.form.remove();if(mode==='replaced-same-key')f.form.replaceWith(f.form.cloneNode(true));if(mode==='changed-key')f.form.dataset.request='new-question';if(mode==='collapsed')f.form.classList.add('collapsed');if(mode==='hidden')f.body.hidden=true;
 f.grow(422);const expected=Math.min(saved.top,Math.max(0,f.scroll.scrollHeight-f.scroll.clientHeight));f.context.restoreScroll(f.scroll,saved);assert.equal(f.scroll.scrollTop,expected);
});
test('offscreen form is not anchored',f=>{f.scroll.scrollTop=0;const saved=f.context.saveScroll(f.scroll);assert.equal(saved.question,null);});
test('new explicit request URL wins over old question anchor',f=>{
 const saved=f.context.saveScroll(f.scroll);f.grow(422);const top=f.scroll.scrollTop;f.w.history.replaceState({},'','#control=exact-chat&request=new-target');f.context.restoreScroll(f.scroll,saved);assert.equal(f.scroll.scrollTop,top);
});
test('explicit target scroll/user movement after capture wins',f=>{
 const saved=f.context.saveScroll(f.scroll);f.grow(422);f.scroll.scrollTop+=200;const top=f.scroll.scrollTop;f.context.restoreScroll(f.scroll,saved);assert.equal(f.scroll.scrollTop,top);
});
test('ordinary message bottom-follow without question remains',f=>{
 f.form.remove();f.scroll.scrollTop=f.scroll.scrollHeight-f.scroll.clientHeight-10;const saved=f.context.saveScroll(f.scroll);assert.equal(saved.question,null);assert.equal(saved.follow,true);f.grow(422);f.context.restoreScroll(f.scroll,saved);assert.equal(f.scroll.scrollTop,f.scroll.scrollHeight-f.scroll.clientHeight);
});
test('history wheel/prepend remains without question anchor',f=>{
 f.form.remove();f.scroll.scrollTop=100;f.scroll._readingHistory=true;const saved=f.context.saveScroll(f.scroll);assert.equal(saved.question,null);assert.equal(saved.follow,false);f.grow(422);f.context.restoreScroll(f.scroll,saved,true);assert.equal(f.scroll.scrollTop,100);
});
console.log('PASS pending question scroll: '+cases.length+' exact-helper cases; '+cases.join('; '));
