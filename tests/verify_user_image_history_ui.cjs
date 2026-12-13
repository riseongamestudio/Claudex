const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8');
function functions(source){return source.slice(source.indexOf('function messageQuote('),source.indexOf('let chatImageViewer;'));}
const dom=new JSDOM('<!doctype html><body></body>',{url:'http://127.0.0.1/',runScripts:'outside-only'}),w=dom.window;
try{
 w.eval(functions(html));
 for(const count of [13,23,101])assert.equal(w.messageAttachments({text:'all images',image_count:count}).count,count);
 assert.equal(w.messageAttachments({text:'<image name=[Image #999999999] path="untrusted"> </image>'}).count,12,'prose marker alone cannot allocate arbitrary previews');
 const render=html.slice(html.indexOf('function renderChatImages('),html.indexOf('function renderLongMessage('));
 w.node=(tag,text,className)=>{const n=w.document.createElement(tag);if(text!==undefined)n.textContent=text;if(className)n.className=className;return n;};
 w.openChatImage=()=>{};w.eval(render);
 const group=w.renderChatImages('00000000-0000-0000-0000-000000000034',{sequence:1},23);
 assert.equal(group.querySelectorAll('img').length,23);
 assert.equal(new URL(group.querySelectorAll('img')[22].src).searchParams.get('image'),'22');
 assert.equal(group.querySelectorAll('img')[22].getAttribute('loading'),'lazy');
 const body='# Files mentioned by the user:\n\n'+Array.from({length:23},(_,i)=>'## file-'+i+'.bin: C:/fixture/file-'+i+'.bin').join('\n\n')+'\n\n## My request:\nAll files';
 const shown=w.messageAttachments({text:body});assert.equal((shown.text.match(/Tệp đính kèm/g)||[]).length,23);
 console.log('PASS user image history renderer: authoritative13/23/101 counts complete, all23 lazy image URLs,23 file labels preserved, untrusted marker fallback bounded; no image decoding/network');
}finally{w.close();}
