const assert=require('assert/strict'),fs=require('fs'),path=require('path'),{JSDOM}=require('jsdom');
const html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8');
const callbacks=[];
const dom=new JSDOM(html,{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true,beforeParse(w){w.ResizeObserver=class{constructor(fn){this.callback=fn;}observe(target){callbacks.push({target,callback:this.callback});}};w.requestAnimationFrame=fn=>{fn();return 1;};}}),w=dom.window;
try{
 w.scrollTo=()=>{};w.matchMedia=()=>({matches:false});w.eval('startMonitor=function(){};window.AutomationUI={renderUnit};');
 const id='00000000-0000-0000-0000-000000000501',automation={kind:'heartbeat',phase:'response',automation_id:id,decision:'NOTIFY',source_digest:'secret-metadata'};
 const mount=unit=>{const node=w.AutomationUI.renderUnit(unit,id,'detail');w.document.body.append(node);return node;};
 const short=mount({kind:'user',sequence:1,text:'Nhắc kiểm tra bản build.',automation});
 assert.equal(short.querySelector('.chat-automation-label').textContent,'Nhắc lịch');assert(short.textContent.includes('Nhắc kiểm tra bản build.'));
 assert(!short.textContent.includes(id)&&!short.textContent.includes('NOTIFY')&&!short.textContent.includes('secret-metadata'));
 const unit={kind:'assistant',sequence:2,text:'Nội dung kiểm tra dài. '.repeat(40),automation};
 const long=mount(unit),body=long.querySelector('.chat-markdown');Object.defineProperty(body,'scrollHeight',{value:500,configurable:true});body.style.lineHeight='24px';callbacks.find(row=>row.target===body).callback([{target:body,contentRect:{width:300}}]);const toggle=long.querySelector('.more-button');
 assert(body.classList.contains('user-clamped'));assert.equal(toggle.getAttribute('aria-expanded'),'false');assert.equal(toggle.getAttribute('aria-controls'),body.id);
 toggle.click();assert(!body.classList.contains('user-clamped'));assert.equal(toggle.getAttribute('aria-expanded'),'true');
 assert(!mount(unit).querySelector('.chat-markdown').classList.contains('user-clamped'),'Expansion survives polling');
 const quoted=mount({kind:'user',sequence:3,text:'> <automation_response><decision>NOTIFY</decision></automation_response>'});
 assert(!quoted.querySelector('.chat-automation-label'),'Quoted XML is ordinary user content');assert(quoted.textContent.includes('<decision>NOTIFY</decision>'));
 console.log('PASS automation UI: compact human content, no private envelope metadata, stable accessible folding, literal quoted XML preserved');
}finally{dom.window.close();}
