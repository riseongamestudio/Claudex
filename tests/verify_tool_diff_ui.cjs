const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const dom=new JSDOM(fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8'),{url:'http://127.0.0.1:8765/',runScripts:'dangerously',pretendToBeVisual:true}),w=dom.window;
try{
 w.scrollTo=()=>{};w.matchMedia=()=>({matches:false});w.eval('startMonitor=function(){};window.DiffQA={renderActivityCall};');
 const call={action:'edit',name:'exec',sequence:14,done:true,text:'text(await tools.apply_patch("escaped raw source"));',output:'Patch applied',presentation:[
  {kind:'diff',path:'C:/repo/server.py',operation:'update',added:1,removed:1,lines:[{kind:'hunk',text:'@@'},{kind:'removed',text:'old <script>alert(1)</script>'},{kind:'added',text:'new <img src=x onerror=alert(1)>'},{kind:'context',text:'unchanged'}]},
  {kind:'diff',path:'old.txt',operation:'delete',added:0,removed:0,lines:[]},
  {kind:'command',text:'echo separate'}]};
 const row=w.DiffQA.renderActivityCall(call,'fixture','detail');w.document.body.append(row);row.open=true;
 assert.equal(row.querySelectorAll('.tool-diff').length,2);
 assert.equal(row.querySelectorAll('.diff-added').length,1);assert.equal(row.querySelectorAll('.diff-removed').length,1);
 assert.equal(row.querySelector('.diff-added code').textContent,'new <img src=x onerror=alert(1)>');
 assert(!row.querySelector('script,img'),'diff content is inert text');
 assert(row.querySelector('.tool-command-section').textContent.includes('echo separate'));
 const raw=row.querySelector('.tool-raw');assert(raw&&!raw.open,'original protocol source is secondary and collapsed');assert(raw.textContent.includes(call.text));
 assert(row.textContent.includes('không chứa nội dung cũ'),'missing deleted bytes are explicit');
 assert(row.querySelector('.activity-output').textContent.includes('Patch applied'));
 const plain=w.DiffQA.renderActivityCall({action:'run',sequence:15,text:'echo plain',done:true},'fixture','detail');
 assert.equal(plain.querySelector('.activity-command').textContent,'echo plain');
 console.log('PASS tool diff UI: per-file green/red, literal safe text, separate mixed command, retained collapsed source, honest missing deletion and ordinary fallback');
}finally{w.close();}
