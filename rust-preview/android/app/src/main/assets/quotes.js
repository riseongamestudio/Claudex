(()=>{
 if(window.CockdexQuotes)return;
 const css=document.createElement('style');
 css.textContent= String.raw`
 .quoteAction{position:fixed;z-index:99999;display:flex;align-items:center;gap:7px;background:#473327;color:#ffe2c6;border:1px solid #986746;border-radius:14px;padding:8px 13px;box-shadow:0 4px 16px #0003;font:600 14px system-ui;cursor:pointer;transition:background .15s,opacity .12s,transform .12s}
 .quoteAction:hover{background:#68472f}.quoteAction:not(.shown){opacity:0;transform:translateY(4px);pointer-events:none}
 .quoteTray{max-height:min(23vh,215px);overflow:auto;display:grid;gap:5px}.quoteTray:empty{display:none}
 .quoteItem{display:flex;align-items:flex-start;gap:4px;background:color-mix(in srgb,#de9154 9%,transparent);border-radius:10px;border-left:3px solid #d89359;margin:3px 4px;padding:5px 6px;animation:quoteIn .16s ease-out}
 .quoteItem button{border-radius:8px;min-width:26px;min-height:26px;padding:4px;display:grid;place-items:center;background:transparent;color:inherit;transition:background .15s}.quoteItem button:hover{background:#d8935933}
 .quoteItem .quoteEdit{flex:1;display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:3;overflow:hidden;white-space:pre-wrap;overflow-wrap:anywhere;font:inherit;font-size:.91em;line-height:1.42;text-align:left;opacity:.8}
 .quoteTray .quoteItem textarea{min-height:54px;max-height:16vh;flex:1;width:0;resize:vertical;color:inherit;font:inherit;font-size:.92em;background:transparent;outline:none;border:0}
 @keyframes quoteIn{from{opacity:0;transform:translateY(5px)}}@media(prefers-reduced-motion:reduce){.quoteItem,.quoteAction{animation:none;transition:none}}
 `;
 document.head.append(css);
 const head='# Quoted message\n',marker='\n\n## My request:\n';
 const parse=raw=>{
  const i=raw.indexOf(marker);
  if(!raw.startsWith(head)||i<0)return [[],raw];
  const groups=raw.slice(head.length,i).split('\n\n');
  if(!groups.every(g=>g.split('\n').every(l=>l.startsWith('> '))))return [[],raw];
  return [groups.map(g=>g.split('\n').map(l=>l.slice(2)).join('\n')),raw.slice(i+marker.length)]
 };
 const prefix=tray=>{
  const items=(tray?.items||[]).filter(s=>s.trim());
  return items.length?head+items.map(s=>s.split('\n').map(l=>'> '+l).join('\n')).join('\n\n')+marker:''
 };
 const boxFor=t=>t.parentElement.querySelector(':scope > textarea');
 function changed(t){
  const hidden=t.parentElement.querySelector('.quoteInput');
  if(hidden){hidden.value=prefix(t);hidden.dispatchEvent(new Event('input',{bubbles:true}))}
  else boxFor(t).dispatchEvent(new Event('input',{bubbles:true}))
 }
 const button=(text,label)=>{const b=document.createElement('button');b.type='button';b.textContent=text;b.title=label;b.setAttribute('aria-label',label);return b};
 const svg=path=>'<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round" stroke-linecap="round" aria-hidden="true"><path d="'+path+'"/></svg>';
 function draw(t){
  t.replaceChildren();
  t.items.forEach((text,i)=>{
   const row=document.createElement('div');row.className='quoteItem';
   const edit=button(text,'Sửa trích dẫn'),remove=button('','Bỏ trích dẫn');edit.className='quoteEdit';remove.innerHTML=svg('M6 6l12 12M18 6L6 18');
   remove.onmousedown=e=>e.preventDefault();
   remove.onclick=()=>{if(boxFor(t).readOnly)return;t.items.splice(i,1);changed(t);draw(t);boxFor(t).focus()};
   edit.onclick=()=>{
    if(boxFor(t).readOnly)return;
    const f=document.createElement('textarea');f.value=t.items[i];f.setAttribute('aria-label','Sửa trích dẫn');edit.replaceWith(f);
    const old=f.value;
    f.oninput=()=>{t.items[i]=f.value;changed(t)};
    const finish=()=>{if(!f.isConnected)return;if(!f.value.trim()){t.items.splice(i,1);draw(t);changed(t)}else{edit.textContent=f.value;f.replaceWith(edit)}};
    f.onkeydown=e=>{if(e.isComposing)return;if(e.key==='Escape'){f.value=old;f.oninput();finish()}else if(e.key==='Enter'&&!e.shiftKey){e.preventDefault();finish();boxFor(t).focus()}};
    f.onblur=finish;
    f.focus();f.style.height=f.scrollHeight+'px'
   };
   row.append(edit,remove);t.append(row)
  })
 }
 function restore(t,raw){const [items,body]=parse(raw||'');t.items=items;draw(t);return body}
 function blocks(raw){const [q,text]=parse(raw);const out=q.map(s=>[true,s]);if(text.trim())out.push([false,text.trim()]);return out}
 window.CockdexQuotes={restore,prefix,parse,blocks};window.dispatchEvent(new Event('quotes-ready'));
 const action=button('','Trả lời đoạn đã chọn');action.innerHTML=svg('M9 5l-6 6 6 6M3 11h10q7 0 8 8')+'Trả lời';action.className='quoteAction';document.body.append(action);
 let pending;
 const hide=()=>{pending=null;action.classList.remove('shown');action.tabIndex=-1;action.setAttribute('aria-hidden','true')};hide();
 function update(){
  const sel=getSelection();
  if(!sel?.rangeCount||sel.isCollapsed)return hide();
  const range=sel.getRangeAt(0),stream=range.startContainer.parentElement?.closest('.chatPane .stream,#stream');
  if(!stream||!stream.contains(range.endContainer)||!stream.getClientRects().length)return hide();
  const t=stream.parentElement.querySelector('.composer .quoteTray')|| (stream.id==='stream'&&document.querySelector('#compose .quoteTray'));
  const text=sel.toString().trim(),r=range.getBoundingClientRect();
  if(!text||!t||boxFor(t)?.readOnly||!t.parentElement.getClientRects().length||!r.height)return hide();
  pending={t,text,stream};action.tabIndex=0;action.removeAttribute('aria-hidden');
  action.style.left=Math.max(6,Math.min(innerWidth-action.offsetWidth-6,r.left+(r.width-action.offsetWidth)/2))+'px';
  action.style.top=Math.max(6,Math.min(innerHeight-action.offsetHeight-6,r.top>action.offsetHeight+9?r.top-action.offsetHeight-6:r.bottom+6))+'px';
  action.classList.add('shown')
 }
 action.onpointerdown=e=>e.preventDefault();
 action.onclick=()=>{
  if(!pending)return;
  const {t,text,stream}=pending;hide();
  if(!t.isConnected||!stream.isConnected||boxFor(t).readOnly)return;
  (t.items??=[]).push(text);draw(t);changed(t);getSelection().removeAllRanges();t.scrollTop=t.scrollHeight;boxFor(t).focus({preventScroll:true})
 };
 document.addEventListener('selectionchange',update);document.addEventListener('pointerup',e=>{if(!action.contains(e.target))update()});
 document.addEventListener('scroll',e=>{if(pending&&e.target===pending.stream)update()},true);
 window.addEventListener('resize',hide);document.addEventListener('keydown',e=>{if(e.key==='Escape')hide()});
})();