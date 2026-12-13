/** Actual renderCollection, deterministic DOM displacement; no native layout claim. */
const assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm'),{JSDOM}=require('jsdom');
const html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8'),start=html.indexOf('function renderCollection('),end=html.indexOf('function renderState(',start);
assert(start>=0&&end>start);
for(const [name,view,effectiveSplit]of [['mobile saved split','split',false],['desktop split','split',true],['ordinary rows','rows',false]]){
 const dom=new JSDOM('<div class="overview-content"><div class="overview-list"><div id="overview-collection"></div></div></div><div id="session-count"></div>'),d=dom.window.document;
 try{
  const outer=d.querySelector('.overview-content'),list=d.querySelector('.overview-list'),collection=d.getElementById('overview-collection'),actual=effectiveSplit?list:outer,other=effectiveSplit?outer:list;
  actual.scrollTop=327;other.scrollTop=91;const session={id:'fixture'},cards=new Map();let displaced=0;
  const context={window:{chatShell:{overviewIsSplit:()=>effectiveSplit},scrollY:0,scrollTo(){throw Error('Unexpected window scroll');}},
   settings:{view,density:'compact',group:'none'},cards,groupNodes:new Map(),collapsed:{},overlayId:null,
   visibleGroups:()=>({sessions:[session],groups:[{key:'fixture',name:'Fixture',total:1,totals:{requests:0,tokens:0,errors:0},items:[session]}],hidden:0}),
   node:(tag,text,cls)=>{const el=d.createElement(tag);if(text!==undefined)el.textContent=text;if(cls)el.className=cls;return el;},
   num:String,short:String,saveGroups(){},saveScroll(){throw Error('No existing feed requires measurement');},wheelProtected:()=>false,
   syncChildren:(parent,children)=>parent.replaceChildren(...children),reconcileMetadata:(_parent,children)=>children,
   place:(parent,child,index)=>{if(parent.children[index]!==child)parent.insertBefore(child,parent.children[index]||null);},
   cardFor:()=>{const root=d.createElement('article');root.dataset.session=session.id;cards.set(session.id,{root});actual.scrollTop=17;displaced++;return root;},
   $:id=>d.getElementById(id)};
  vm.createContext(context);vm.runInContext(html.slice(start,end)+'globalThis.run=renderCollection;',context);
  context.run({},collection);
  assert.equal(displaced,1,name+': fixture must exercise a real card update');
  assert.equal(actual.scrollTop,327,name+': refresh restores the actual scroller after DOM displacement to17');
  assert.equal(other.scrollTop,91,name+': refresh leaves the non-scrolling child/parent untouched');
  assert.equal(collection.querySelectorAll('[data-session]').length,1);
 }finally{dom.window.close();}
}
console.log('PASS overview refresh scroll: actual renderCollection restores327 after card update displaces17; mobile saved split, desktop split and ordinary rows preserve their correct scroller');
