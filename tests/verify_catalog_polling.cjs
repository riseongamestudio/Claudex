/* Focused network/render contract for the actual index refresh implementation. */
const fs=require('node:fs'),vm=require('node:vm'),assert=require('node:assert/strict');
const html=fs.readFileSync(require('node:path').join(__dirname,'../app/index.html'),'utf8');
const start=html.indexOf('const fullFeeds=new Map();'),end=html.indexOf('\nfunction renderAccounts(',start);
assert(start>0&&end>start);
let now=30000;const requests=[],details=[],renders=[],history=[],timers=[];
let gate=null;
class Clock extends Date{static now(){return now;}}
const context={URLSearchParams,JSON,Map,Date:Clock,console,Promise,
 window:{chatShell:{},monitorControl:{owns:()=>false},CockdexStartup:{complete(){},failed(){}}},
 document:{hidden:false},settings:{window:'2d',source:'desktop',view:'split',density:'compact'},
 activePage:'tasks',selected:'outside-filter',epoch:0,busy:false,queued:false,timer:null,lastData:null,
 overlayId:null,views:{panel:{id:'outside-filter',offset:0,signature:'ready',requestKey:''}},
 cards:new Map([['hidden-card',{id:'hidden-card',history:true,feed:{isConnected:true},session:{entries_seen:2,status:'running'},historySeen:1,historyStatus:'idle'}]]),
 params:()=>new URLSearchParams({window:context.settings.window}),
 api:async(path,p)=>{requests.push({path,params:new URLSearchParams(p),time:now});if(gate)await gate;return {now:now/1000,window:context.settings.window,loading_sessions:9,sessions:[{id:'other',entries_seen:2,status:'idle'}]};},
 renderState:data=>{context.lastData=data;renders.push(data);},
 requestDetail:async(view,key)=>{view.requestKey=key;details.push({id:view.id,time:now});},
 canPageCard:()=>true,loadCardHistory:async card=>{history.push(card.id);},
 visibleGroups:()=>({groups:[]}),setText(){},$:()=>({className:''}),
 clearTimeout(){},setTimeout:(fn,ms)=>{timers.push(ms);return timers.length;}};
vm.createContext(context);vm.runInContext(html.slice(start,end)+'\nglobalThis.runRefresh=refresh;',context);
(async()=>{
 await context.runRefresh();assert.equal(requests.length,1);assert.equal(requests[0].params.get('feeds'),'none');
 assert.equal(details[0].id,'outside-filter');assert.equal(history.length,0);assert.equal(timers.at(-1),3000,'Hidden catalog loading must not accelerate chat polling');
 now+=3000;await context.runRefresh();assert.equal(requests.length,1);assert.equal(details.length,2,'Selected outside-filter chat detail stopped updating');assert.equal(renders.length,1,'Unchanged cached catalog was rerendered');
 now+=3000;await context.runRefresh();assert.equal(requests.length,1);
 now+=3000;await context.runRefresh();assert.equal(requests.length,2,'Catalog must still update while a chat is open');
 now+=100;await context.runRefresh(true);assert.equal(requests.length,3,'Explicit Refresh must bypass cache');
 context.selected='new-chat';context.views.panel.id='new-chat';now+=100;await context.runRefresh();assert.equal(requests.length,4,'Selection change must invalidate catalog identity');
 context.settings.source='all';now+=100;await context.runRefresh();assert.equal(requests.length,5,'Source change must fetch immediately');
 context.settings.window='7d';now+=100;await context.runRefresh();assert.equal(requests.length,6,'Window change must fetch immediately');
 context.activePage='overview';context.settings.view='rows';context.settings.density='full';now+=100;await context.runRefresh();
 assert.equal(requests.length,7,'Returning to overview must fetch immediately');assert.equal(requests.at(-1).params.get('feeds'),'full');assert.equal(history.length,1);assert.equal(timers.at(-1),800);
 context.document.hidden=true;now+=10000;await context.runRefresh();assert.equal(requests.length,7,'Hidden document made a new request');
 context.document.hidden=false;context.activePage='tasks';context.settings.view='split';let release;gate=new Promise(resolve=>release=resolve);
 const pending=context.runRefresh(true);await Promise.resolve();const count=requests.length;
 await context.runRefresh(true);assert.equal(requests.length,count,'Overlapping refresh dispatched a duplicate fetch');
 context.epoch++;const rendered=renders.length;release();await pending;gate=null;assert.equal(renders.length,rendered,'Stale epoch replaced current catalog');
 await context.runRefresh();assert.equal(requests.length,count+1,'Queued explicit refresh was lost after selection race');
 assert(/await refresh\(true\)/.test(html),'Manual refresh button does not request immediate catalog');
 context.activePage='overview';context.settings.view='split';context.window.chatShell.overviewIsSplit=()=>false;
 const hiddenDetailCount=details.length;now+=3000;await context.runRefresh(true);
 assert.equal(details.length,hiddenDetailCount,'Mobile list-only overview must not fetch its hidden selected detail');
 context.window.chatShell.overviewIsSplit=()=>true;now+=3000;await context.runRefresh(true);
 assert.equal(details.length,hiddenDetailCount+1,'Desktop split overview still refreshes its visible selected detail');
 console.log('PASS catalog polling: selected detail3s/outside filter, catalog9s, loading does not accelerate hidden catalog, immediate manual/source/window/selection/overview, no hidden histories/render or overlapping/stale responses');
})().catch(error=>{console.error(error);process.exitCode=1;});
