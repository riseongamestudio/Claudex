const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),{JSDOM}=require('jsdom');
const html=fs.readFileSync(path.join(__dirname,'../app/index.html'),'utf8'),css=fs.readFileSync(path.join(__dirname,'../app/chat-shell.css'),'utf8');
const dom=new JSDOM('<!doctype html><body></body>',{url:'http://127.0.0.1/',runScripts:'outside-only'}),w=dom.window;
try{
 w.node=(tag,text,cls)=>{const n=w.document.createElement(tag);if(text!==undefined)n.textContent=text;if(cls)n.className=cls;return n;};
 w.eval(html.slice(html.indexOf('function appendInline('),html.indexOf('function clockText(')));
 const input='Private folder viewers:\n\n| first.person@example.invalid |\n| ----------------------------- |\n| second.person@example.invalid |\n| third.person@example.invalid |\n';
 const one=w.renderMarkdown(input);assert.equal(one.querySelectorAll('table').length,1);assert.equal(one.querySelectorAll('th').length,1);assert.equal(one.querySelectorAll('tbody tr').length,2);assert.equal(one.querySelector('th').textContent,'first.person@example.invalid');assert(!one.textContent.includes('---'));assert(!one.textContent.includes('|'));assert(one.textContent.includes('Private folder viewers:'));
 const multi=w.renderMarkdown('| Name | Value | Note |\n| :--- | ---: | :---: |\n| **First** | 42 | `x|y` |\n| [Second](https://example.com) | 7 | a\\|b |\nAfter table');
 assert.equal(multi.querySelectorAll('th').length,3);assert.equal(multi.querySelectorAll('tbody tr').length,2);assert.equal(multi.querySelector('strong').textContent,'First');assert.equal(multi.querySelector('code').textContent,'x|y');assert.equal(multi.querySelectorAll('tbody tr')[1].lastChild.textContent,'a|b');assert.equal(multi.querySelectorAll('th')[1].style.textAlign,'right');assert.equal(multi.querySelectorAll('th')[2].style.textAlign,'center');assert(multi.lastChild.textContent.includes('After table'));assert.equal(multi.querySelector('a').rel,'noopener noreferrer');
 for(const source of ['a | b\nnot | delimiter','| one | two |\n| --- |','| ordinary | content |'])assert.equal(w.renderMarkdown(source).querySelectorAll('table').length,0);
 const code=w.renderMarkdown('```markdown\n| Header |\n| --- |\n| literal |\n```');assert(!code.querySelector('table'));assert(code.querySelector('pre').textContent.includes('| --- |'));
 const bad=w.renderMarkdown('| Column |\n| --- |\n| <img src=x onerror=alert(1)> |\n| [unsafe](javascript:alert) |');assert(!bad.querySelector('img,script'));assert(!bad.querySelector('a'));assert(bad.textContent.includes('<img'));
 const malformed=w.renderMarkdown('| Column |\n| --- |\n| extra | cells |\nTail');assert(malformed.textContent.includes('extra | cells'),'extra cells must not silently disappear');assert(malformed.textContent.includes('Tail'));
 const unfinished=w.renderMarkdown('| Column |\n| --- |\n| `unfinished|');assert(unfinished.textContent.includes('`unfinished|'),'unclosed inline code at trailing pipe stays visible');
 const adjacent=w.renderMarkdown('| A |\n| --- |\n| a |\n\n| B | C |\n| --- | --- |\n| b | c |');assert.equal(adjacent.querySelectorAll('table').length,2);
 assert(css.includes('.chat-markdown table.markdown-table')&&css.includes('table-layout:fixed')&&css.includes('overflow-wrap:anywhere'));
 const region=one.querySelector('[role=region]');assert.equal(region.tabIndex,0);assert.equal(region.getAttribute('aria-label'),'Bảng trong tin nhắn');
 console.log('PASS safe Markdown tables: exact one-column user shape, multiple columns/alignment, escaped and code pipes, inline links/bold/code, code fences, malformed/no data loss, no HTML/unsafe URL execution, scoped responsive CSS');
}finally{w.close();}
