const assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const {performance:clock}=require('node:perf_hooks'),{JSDOM}=require('jsdom');
const html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8');
const extract=(start,end)=>{const a=html.indexOf(start),b=html.indexOf(end,a);assert(a>=0&&b>a);return html.slice(a,b);};
const dom=new JSDOM('<!doctype html><body></body>',{pretendToBeVisual:true}),w=dom.window;
let renders=0,protectedFeed=false;
const context={
 wheelProtected:()=>protectedFeed,wheelTarget:{classList:{contains:()=>true}},
 unitKey:unit=>String(unit.sequence),animateNode(){},
 renderUnit(unit){renders++;const article=w.document.createElement('article'),input=w.document.createElement('input');input.value=unit.text;article.append(input);return article;}
};
vm.createContext(context);
vm.runInContext(extract('function projectedSendIds(','function historyUnits(')+extract('function syncChildren(','// Reconcile metadata')+extract('function syncTranscript(','function bindCardFeed(')+'\nglobalThis.run=syncTranscript;',context);
const unit=(sequence,text='Message '+sequence)=>({kind:'assistant',sequence,text});
const mount=()=>{const parent=w.document.createElement('section');w.document.body.append(parent);return parent;};
const nodes=parent=>Array.from(parent.childNodes);
const watch=parent=>{const observer=new w.MutationObserver(()=>{});observer.observe(parent,{attributes:true,childList:true,subtree:true,characterData:true});return observer;};
try{
 const parent=mount(),messages=[unit(1),unit(2),unit(3),unit(4)],prefix=w.document.createElement('header');
 context.run(parent,messages,'fixture','detail',[prefix]);
 const original=new Map(messages.map(message=>[message.sequence,parent._unitNodes.get('assistant:'+message.sequence).el]));
 const focused=original.get(3).firstChild;focused.focus();focused.setSelectionRange(2,5);
 const observer=watch(parent),renderCount=renders;
 // Accessing or repeatedly indexing a live collection caused the large-history
 // regression. Even an unchanged pass must not consult parent.children.
 Object.defineProperty(parent,'children',{configurable:true,get(){throw new Error('live children collection accessed');}});
 context.run(parent,messages.map(message=>({...message})),'fixture','detail',[prefix]);
 assert.equal(renders,renderCount,'equal message values retain keyed rendered nodes');
 assert.equal(observer.takeRecords().length,0,'unchanged reconciliation performs zero DOM mutations');
 assert.equal(w.document.activeElement,focused);assert.equal(focused.selectionStart,2);assert.equal(focused.selectionEnd,5);
 // Reordering other rows, inserting history and replacing the heading must
 // preserve the focused message without detaching its existing subtree.
 const nextPrefix=w.document.createElement('header'),older=unit(0);
 context.run(parent,[older,messages[1],messages[0],messages[2],messages[3]],'fixture','detail',[nextPrefix]);
 assert.deepEqual(nodes(parent),[nextPrefix,parent._unitNodes.get('assistant:0').el,original.get(2),original.get(1),original.get(3),original.get(4)]);
 assert(!prefix.isConnected);assert.equal(w.document.activeElement,focused);assert.equal(focused.selectionStart,2);
 context.run(parent,[messages[1],messages[2]],'fixture','detail',[nextPrefix]);
 assert.deepEqual(nodes(parent),[nextPrefix,original.get(2),original.get(3)]);
 assert.equal(parent._unitNodes.size,2);assert(!original.get(1).isConnected);assert(!original.get(4).isConnected);
 assert.equal(w.document.activeElement,focused,'removing unrelated history preserves focus');
 observer.takeRecords();const unchangedRenderCount=renders;
 context.run(parent,[{...messages[1]},messages[2]],'fixture','detail',[nextPrefix]);
 assert.equal(observer.takeRecords().length,0);assert.equal(renders,unchangedRenderCount);
 context.run(parent,[unit(2,'Updated message'),messages[2]],'fixture','detail',[nextPrefix]);
 assert.notEqual(parent._unitNodes.get('assistant:2').el,original.get(2),'changed content replaces only its keyed article');
 assert.equal(parent._unitNodes.get('assistant:3').el,original.get(3));assert.equal(w.document.activeElement,focused);
 const beforeProtected=nodes(parent);protectedFeed=true;context.run(parent,[unit(99)],'fixture','detail');
 assert.deepEqual(nodes(parent),beforeProtected,'protected output is not reconciled while being read');protectedFeed=false;
 context.run(parent,[],'fixture','detail');assert.equal(parent.childNodes.length,0);assert.equal(parent._unitNodes.size,0);
 observer.disconnect();parent.remove();

 // Exercise the supported state-preserving move API as well as insertBefore
 // fallback above, using actual nodes and requested sibling positions.
 const movable=mount(),a=w.document.createElement('div'),b=w.document.createElement('div');
 movable.append(a,b);let moves=0;movable.moveBefore=function(child,before){moves++;this.insertBefore(child,before);};
 context.syncChildren(movable,[b,a]);assert.deepEqual(nodes(movable),[b,a]);assert.equal(moves,1);
 context.syncChildren(movable,[b,a]);assert.equal(moves,1,'ordered children need no additional moves');movable.remove();

 const measurements=[];
 for(const count of [100,1000,5000]){
  const feed=mount(),entries=Array.from({length:count},(_,index)=>unit(index+1,'Synthetic '+index));
  context.run(feed,entries,'benchmark','detail');const first=feed.firstChild,rendered=renders,o=watch(feed),times=[];
  Object.defineProperty(feed,'children',{configurable:true,get(){throw new Error('live children collection accessed');}});
  for(let repeat=0;repeat<5;repeat++){const start=clock.now();context.run(feed,entries,'benchmark','detail');times.push(clock.now()-start);}
  const records=o.takeRecords();assert.equal(records.length,0,count+' unchanged units must cause zero mutations');
  assert.equal(feed.firstChild,first);assert.equal(renders,rendered);assert.equal(feed._unitNodes.size,count,'full loaded history remains present');
  measurements.push({units:count,medianMs:+times.sort((a,b)=>a-b)[2].toFixed(2),mutations:records.length});o.disconnect();feed.remove();
 }
 console.log('PASS transcript reconciliation: zero unchanged mutations/live collection reads, keyed reorder/insert/remove/prefix/content updates, focus/selection, protected output and full5000-unit history');
 if(process.argv.includes('--benchmark'))console.log('Host JSDOM only: '+JSON.stringify(measurements));
}finally{dom.window.close();}
