/** One physical primary action; Enter on an empty running draft must not interrupt. */
const fs=require('node:fs'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const id='00000000-0000-0000-0000-000000000901';
const tick=()=>new Promise(resolve=>setTimeout(resolve,25));
(async()=>{const dom=new JSDOM('<body><section id="host"></section></body>',{url:'http://127.0.0.1:8765/',runScripts:'outside-only',pretendToBeVisual:true}),w=dom.window;try{
 w.matchMedia=()=>({matches:false});w.HTMLElement.prototype.scrollIntoView=()=>{};
 let state={version:1,threads:[{id,title:'Fixture',status:'idle',messages:[]}],pending:[]};const posts=[];
 w.fetch=async(url,options={})=>{if(url.endsWith('/status'))return{ok:true,json:async()=>({local:true,authenticated:true,csrf:'fixture'})};if(options.body){posts.push(JSON.parse(options.body));return{ok:true,json:async()=>({accepted:true})};}return{ok:true,json:async()=>structuredClone(state)};};
 w.eval(fs.readFileSync(require('node:path').join(__dirname,'../app/control.js'),'utf8'));await tick();w.monitorControl.embed(w.document.getElementById('host'),id);await tick();
 const d=w.document,form=d.querySelector('.control-composer'),input=form.querySelector('textarea'),primary=form.querySelector('[type=submit]');
 const text=value=>{input.value=value;input.dispatchEvent(new w.Event('input',{bubbles:true}));};
 assert.equal(form.querySelectorAll('[type=submit]').length,1);assert(!form.querySelector('.control-stop'));assert(primary.disabled);assert.equal(primary.dataset.action,'send');
 text('Unsent source question');assert(!primary.disabled);assert.equal(primary.dataset.action,'send');
 state.version++;state.threads[0].status='running';d.dispatchEvent(new w.Event('visibilitychange'));await tick();assert.equal(primary.dataset.action,'send','a ready draft can steer an active turn');
 text('');assert.equal(primary.dataset.action,'stop');assert(!primary.disabled);form.dispatchEvent(new w.Event('submit',{bubbles:true,cancelable:true}));await tick();assert.equal(posts.length,0,'empty Enter/form submission never stops');
 primary.click();primary.click();await tick();assert.equal(posts.length,1);assert.equal(posts[0].action,'interrupt');assert.equal(posts[0].thread_id,id);assert(primary.disabled,'pending/accepted interruption cannot be repeated');
 state.version++;state.threads[0].status='idle';w.monitorControl.observeThreadState(id,'idle');d.dispatchEvent(new w.Event('visibilitychange'));await tick();assert.equal(primary.dataset.action,'send');assert(primary.disabled);
 text('Keep this draft');primary.click();await tick();assert.equal(posts.length,2);assert.equal(posts[1].action,'send');assert.equal(posts[1].text,'Keep this draft');assert.equal(input.value,'');assert(primary.disabled);
 console.log('PASS unified primary composer: empty disabled, draft Send/active steer, active empty Stop, no empty-Enter interruption, one dispatch and unchanged send route');
}finally{dom.window.close();}})().catch(e=>{console.error(e);process.exitCode=1;});
