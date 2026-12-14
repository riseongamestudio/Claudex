const assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),{JSDOM}=require('jsdom');
const html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8');
const dom=new JSDOM('<!doctype html><body></body>',{url:'http://127.0.0.1/',runScripts:'outside-only'}),w=dom.window;
try{
 w.node=(tag,text,cls)=>{const n=w.document.createElement(tag);if(text!==undefined)n.textContent=text;if(cls)n.className=cls;return n;};
 w.eval(html.slice(html.indexOf('function renderUnit('),html.indexOf('// CHAT_END')));
 const text='Yêu cầu thất bại. Đã đổi tài khoản để tiếp tục.',row=w.renderUnit({kind:'provider_notice',text},'fixture');
 w.document.body.append(row);
 assert.equal(row.tagName,'ASIDE');assert.equal(row.getAttribute('role'),'status');
 assert.equal(row.querySelector('.chat-provider-notice-label').textContent,'Đổi tài khoản');
 assert.equal(row.querySelector('p').textContent,text);
 assert(!row.classList.contains('chat-message')&&!row.classList.contains('assistant'));
 console.log('PASS distinct provider notice presentation and intact reason');
}finally{w.close();}
