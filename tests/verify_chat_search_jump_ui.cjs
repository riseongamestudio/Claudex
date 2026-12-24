const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const id='00000000-0000-0000-0000-000000000032',html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8');
(async()=>{
 const dom=new JSDOM(html,{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window;
 try{
  w.scrollTo=()=>{};w.matchMedia=()=>({matches:false});w.HTMLElement.prototype.scrollIntoView=function(){this.dataset.scrolled='true';};
  w.eval('startMonitor=function(){};window.JumpQA={views,renderDetail};');
  const view=w.JumpQA.views.panel;view.id=id;
  const old={kind:'assistant',sequence:1,text:'Old literal [needle] <script>safe</script> second [needle]',timestamp:1},recent={kind:'assistant',sequence:2,text:'Current answer',timestamp:2};
  const data={session:{id,title:'Search fixture',status:'done',accounts:[],requests:0},timeline:[recent],history_entries:[recent],history_before:0,history_version:'v1',entries_seen:2,requests:[],offset:0,limit:20,request_total:0};
  w.JumpQA.renderDetail(data,view);
  const calls=[];w.fetch=async url=>{calls.push(new URL(url,w.location));return{ok:true,json:async()=>({id,sequence:1,entries:[old,recent],before:0,end:2,entries_seen:2,history_version:'v1'})};};
  await w.jumpToChatSearchResult({thread_id:id,sequence:1,history_version:'v1',q:'[needle]'});
  const target=w.document.querySelector('[data-unit-key="assistant:1"]');assert(target&&target.textContent.includes('Old literal'));
  assert.equal(target.querySelector('mark').textContent,'[needle]');assert.equal(target.querySelector('mark').dataset.scrolled,'true');assert(!target.querySelector('script'));
  assert.equal(calls[0].pathname,'/api/chat-search-context');
  await w.jumpToChatSearchResult({thread_id:id,sequence:1,history_version:'v1',q:'[needle]',source_match_start:old.text.lastIndexOf('[needle]')});
  assert.equal(w.document.querySelectorAll('[data-unit-key="assistant:1"] mark')[1].dataset.scrolled,'true','different occurrence in same message scrolls to the selected occurrence');
  let release,cancelled=false;
  w.fetch=async()=>new Promise(resolve=>{release=()=>resolve({ok:true,json:async()=>({id,sequence:1,entries:[old,recent],before:0,history_version:'v1'})});});
  const pending=w.jumpToChatSearchResult({thread_id:id,sequence:1,history_version:'v1',q:'Cancelled',isCurrent:()=>!cancelled});cancelled=true;release();await assert.rejects(pending);
  assert(!w.document.querySelector('mark')?.textContent.includes('Cancelled'),'cancelled jump cannot merge or scroll after closing search');
  const count=calls.length;await assert.rejects(w.jumpToChatSearchResult({thread_id:'00000000-0000-0000-0000-000000000099',sequence:1,history_version:'v1',q:'x'}));assert.equal(calls.length,count);
  w.fetch=async()=>({ok:true,json:async()=>({id,sequence:1,entries:[old],history_version:'foreign'})});
  await assert.rejects(w.jumpToChatSearchResult({thread_id:id,sequence:1,history_version:'v1',q:'x'}));
  const annotated={kind:'user',sequence:1,timestamp:1,text:'# Response annotations:\n<response-annotations>\n'+JSON.stringify([{text:'Selected needle',annotation:'Comment needle'}])+'\n</response-annotations>\n\n## My request:\nContinue.'};
  w.fetch=async()=>({ok:true,json:async()=>({id,sequence:1,entries:[annotated,recent],before:0,history_version:'v1'})});
  await w.jumpToChatSearchResult({thread_id:id,sequence:1,history_version:'v1',q:'needle',source_match_start:'Selected needle\n\nComment '.length});
  const annotationRow=w.document.querySelector('[data-unit-key="user:1"]'),annotationMarks=annotationRow.querySelectorAll('mark');assert.equal(annotationMarks.length,2,'nested annotation markdown must not double-highlight');assert.equal(annotationMarks[1].dataset.scrolled,'true','annotation search uses visible quote/comment offsets');assert(!annotationRow.textContent.includes('response-annotations'));
  let ownedContext;w.monitorControl={owns:()=>true,showSearchContext:(thread,fragment)=>{ownedContext=fragment;w.document.body.append(fragment);return thread===id;}};
  w.fetch=async()=>({ok:true,json:async()=>({id,sequence:1,entries:[old,recent],before:0,history_version:'v1'})});
  await w.jumpToChatSearchResult({thread_id:id,sequence:1,history_version:'v1',q:'[needle]'});assert(ownedContext.querySelector('mark'),'owned chat receives the same safe typed context');
  console.log('PASS real search-context jump: old history merge, safe literal highlight, scroll target, exact thread/version fences and owned history');
 }finally{w.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
