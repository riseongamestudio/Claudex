(()=>{
 if(window.ClaudexQuotes)return;
 const css=document.createElement('style');
 css.textContent= String.raw`
 .quoteAction{position:fixed;z-index:99999;display:flex;align-items:center;gap:7px;background:#473327;color:#ffe2c6;border:1px solid #986746;border-radius:14px;padding:8px 13px;box-shadow:0 4px 16px #0003;font:600 14px system-ui;cursor:pointer;transition:background .15s,opacity .12s,transform .12s}
 .quoteAction:hover{background:#68472f}.quoteAction:not(.shown){opacity:0;transform:translateY(4px);pointer-events:none}
 .quoteTray{max-height:min(23vh,215px);overflow:auto;display:grid;gap:5px}.quoteTray:empty{display:none}
 .quoteItem{display:flex;align-items:flex-start;gap:4px;background:color-mix(in srgb,#de9154 9%,transparent);border-radius:10px;border-left:3px solid #d89359;margin:3px 4px;padding:5px 6px;animation:quoteIn .16s ease-out}
 .quoteItem button{border-radius:8px;min-width:26px;min-height:26px;padding:4px;display:grid;place-items:center;background:transparent;color:inherit;transition:background .15s}.quoteItem button:hover{background:#d8935933}
 .quotePair{flex:1;min-width:0;padding:3px 6px}
 .quotePair blockquote{margin:0 0 4px;font-size:.91em;opacity:.72;line-height:1.42;white-space:pre-wrap;overflow-wrap:anywhere;max-height:5.7em;overflow:auto;user-select:text;-webkit-user-select:text}
 .quoteTray .quotePair textarea{display:block;box-sizing:border-box;min-height:32px;max-height:15vh;width:100%;resize:none;color:inherit;font:inherit;line-height:1.45;padding:5px 0;background:transparent;outline:none;border:0;border-top:1px solid #d8935938;border-radius:0;field-sizing:content}
 .quoteItem:focus-within{border-left-color:#ee9c53;background:color-mix(in srgb,#de9154 15%,transparent)}
 .replyBody span+span{display:block;margin-top:.6em}
 @keyframes quoteIn{from{opacity:0;transform:translateY(5px)}}@media(prefers-reduced-motion:reduce){.quoteItem,.quoteAction{animation:none;transition:none}}
 `;
 document.head.append(css);
 const head='# Response annotations:\n<response-annotations>\n',tail='\n</response-annotations>\n\n## My request:\n';
 const parse=raw=>{
  if(raw.startsWith(head)){
   const i=raw.indexOf(tail,head.length);
   if(i>=0)try{
    const rows=JSON.parse(raw.slice(head.length,i));
    if(Array.isArray(rows)&&rows.every(x=>typeof x?.text==='string'&&typeof x.annotation==='string'))return [rows,raw.slice(i+tail.length)]
   }catch{}
  }
  const legacy='# Quoted message\n',marker='\n\n## My request:\n',i=raw.indexOf(marker);
  if(!raw.startsWith(legacy)||i<0)return [[],raw];
  const groups=raw.slice(legacy.length,i).split('\n\n');
  if(!groups.every(g=>g.split('\n').every(l=>l.startsWith('> '))))return [[],raw];
  return [groups.map(g=>({text:g.split('\n').map(l=>l.slice(2)).join('\n'),annotation:''})),raw.slice(i+marker.length)]
 };
 const prefix=t=>t?.items?.length?head+JSON.stringify(t.items).replaceAll('<','\\u003c')+tail:'';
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
  t.items.forEach((item,i)=>{
   const row=document.createElement('div'),pair=document.createElement('div'),q=document.createElement('blockquote'),f=document.createElement('textarea');
   row.className='quoteItem';pair.className='quotePair';q.textContent=item.text;
   f.rows=1;f.value=item.annotation;f.placeholder='Trả lời đoạn này…';f.setAttribute('aria-label','Câu trả lời '+(i+1));
   f.oninput=()=>{item.annotation=f.value;changed(t)};
   f.onkeydown=e=>{if(e.isComposing||e.keyCode===229||e.key!=='Enter'||e.shiftKey)return;
    e.preventDefault();if(!e.repeat)(t.children[i+1]?.querySelector('textarea')||boxFor(t)).focus()};
   const remove=button('','Bỏ cặp trả lời');remove.innerHTML=svg('M6 6l12 12M18 6L6 18');
   remove.onmousedown=e=>e.preventDefault();
   remove.onclick=()=>{if(boxFor(t).readOnly)return;t.items.splice(i,1);draw(t);changed(t);boxFor(t).focus()};
   pair.append(q,f);row.append(pair,remove);t.append(row)
  })
  const box=boxFor(t);
  if(!t.lockObserver){
   const sync=()=>t.querySelectorAll('textarea').forEach(f=>f.readOnly=box.readOnly||box.disabled);
   t.lockObserver=new MutationObserver(sync);t.lockObserver.observe(box,{attributes:true,attributeFilter:['readonly','disabled']});sync()
  }
 }
 function restore(t,raw){const [items,body]=parse(raw||'');t.items=items;draw(t);return body}
 function blocks(raw){const [q,text]=parse(raw);const out=q.flatMap(x=>[[true,x.text.trim()],[false,x.annotation.trim()]]).filter(x=>x[1]);if(text.trim())out.push([false,text.trim()]);return out}
 window.ClaudexQuotes={restore,prefix,parse,blocks};window.dispatchEvent(new Event('quotes-ready'));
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
  action.style.top=Math.max(6,Math.min(innerHeight-action.offsetHeight-6,window.Claudex&&r.bottom+action.offsetHeight+32<innerHeight?r.bottom+24:r.top>action.offsetHeight+9?r.top-action.offsetHeight-6:r.bottom+6))+'px';
  action.classList.add('shown')
 }
 action.onpointerdown=e=>e.preventDefault();
 action.onclick=()=>{
  if(!pending)return;
  const {t,text,stream}=pending;hide();
  if(!t.isConnected||!stream.isConnected||boxFor(t).readOnly)return;
  (t.items??=[]).push({text,annotation:''});draw(t);changed(t);getSelection().removeAllRanges();t.scrollTop=t.scrollHeight;t.lastElementChild.querySelector('textarea').focus({preventScroll:true})
 };
 if(window.Claudex){
  // Provide selection on Android WebViews that swallow the context menu.
  let hold;
  const cancel=()=>clearTimeout(hold);
  document.addEventListener('touchstart',e=>{
   cancel();
   if(e.touches.length!==1||!e.target.closest('#stream')||e.target.closest('button,a,input,textarea,summary'))return;
   const {clientX:x,clientY:y}=e.touches[0];
   hold=setTimeout(()=>{
    const r=document.caretRangeFromPoint?.(x,y);
    if(!r||r.startContainer.nodeType!==3||!e.target.contains(r.startContainer))return;
    const s=getSelection();if(!s.isCollapsed)return;
    s.removeAllRanges();s.addRange(r);
    s.modify('move','backward','word');s.modify('extend','forward','word');update()
   },450)
  },{passive:true});
  for(const type of ['touchmove','touchend','touchcancel'])document.addEventListener(type,cancel,{passive:true});
 }
 document.addEventListener('selectionchange',update);document.addEventListener('pointerup',e=>{if(!action.contains(e.target))update()});
 document.addEventListener('scroll',e=>{if(pending&&e.target===pending.stream)update()},true);
 window.addEventListener('resize',hide);document.addEventListener('keydown',e=>{if(e.key==='Escape')hide()});
})();