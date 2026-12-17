// Shared pointer/wheel image viewer: natural-pixel scale, fit, pinch and pan.
window.cockdexImageViewer = function(v) {
 if(v.__imageViewer)return;
 const img=v.querySelector('img'), meter=v.querySelector('[data-viewer-scale]');
 if(!img)return;
 v.__imageViewer=true;
 const controller=new AbortController();
 const listen=(target,type,handler,options={})=>target.addEventListener(type,handler,{...options,signal:controller.signal});
 let scale=1,fit=1,x=0,y=0,moved=false,imagePointer=false,previous=null,initialized=false;
 const points=new Map();
 const paint=()=>{
  img.style.width=img.naturalWidth+'px';img.style.height=img.naturalHeight+'px';
  img.style.transform=`translate(-50%,-50%) translate(${x}px,${y}px) scale(${scale})`;
  if(meter)meter.textContent=Math.round(scale*100)+'%';
 };
 const reset=()=>{
  if(!img.naturalWidth)return;
  fit=Math.min((v.clientWidth-24)/img.naturalWidth,(v.clientHeight-108)/img.naturalHeight,1);
  fit=Math.max(.001,fit);scale=fit;x=y=0;initialized=true;paint();
 };
 const zoom=(value,cx=0,cy=0)=>{
  const next=Math.min(Math.max(8,fit*8),Math.max(fit*.2,value));
  x=cx-(cx-x)*next/scale;y=cy-(cy-y)*next/scale;scale=next;paint();
 };
 const center=e=>{const r=v.getBoundingClientRect();return {x:e.clientX-r.left-r.width/2,y:e.clientY-r.top-r.height/2}};
 const geometry=()=>{
  const p=[...points.values()];
  return p.length>1?{x:(p[0].x+p[1].x)/2,y:(p[0].y+p[1].y)/2,d:Math.hypot(p[0].x-p[1].x,p[0].y-p[1].y)}:{...p[0],d:0};
 };
 listen(v,'wheel',e=>{
  if(e.target.closest('.viewerTools'))return;
  e.preventDefault();const p=center(e);zoom(scale*Math.exp(-e.deltaY*.002),p.x,p.y);
 },{passive:false});
 listen(v,'pointerdown',e=>{
  if(e.target.closest('.viewerTools')||e.button>0)return;
  if(points.size===0){moved=false;imagePointer=e.target===img;}
  points.set(e.pointerId,center(e));previous=geometry();
  v.setPointerCapture(e.pointerId);
 });
 listen(v,'pointermove',e=>{
  if(!points.has(e.pointerId))return;
  points.set(e.pointerId,center(e));const now=geometry();
  const dx=now.x-previous.x,dy=now.y-previous.y;
  if(Math.abs(dx)+Math.abs(dy)>1||now.d&&Math.abs(now.d-previous.d)>1)moved=true;
  x+=dx;y+=dy;
  if(now.d&&previous.d)zoom(scale*now.d/previous.d,now.x,now.y);else paint();
  previous=now;
 });
 const up=e=>{points.delete(e.pointerId);previous=points.size?geometry():null;};
 listen(v,'pointerup',up);listen(v,'pointercancel',up);
 listen(v,'lostpointercapture',up);
 listen(v,'click',e=>{
  const action=e.target.closest('[data-viewer-action]')?.dataset.viewerAction;
  if(action){
   if(action==='close')return;
   e.preventDefault();e.stopPropagation();
   if(action==='fit')reset();else if(action==='actual'){scale=1;x=y=0;paint()}
   else zoom(scale*(action==='in'?1.3:1/1.3));
   return;
  }
  if(e.isTrusted&&(moved||imagePointer)){e.preventDefault();e.stopPropagation();moved=false;imagePointer=false;}
 },{capture:true});
 listen(v,'dblclick',e=>{if(e.target.closest('.viewerTools'))return;e.preventDefault();const p=center(e);if(scale>fit*1.1)reset();else zoom(Math.max(1,fit*2),p.x,p.y)});
 listen(v,'keydown',e=>{
  if(e.key==='+'||e.key==='='){e.preventDefault();zoom(scale*1.3)}
  else if(e.key==='-'){e.preventDefault();zoom(scale/1.3)}
  else if(e.key==='0'){e.preventDefault();reset()}
  else if(['ArrowLeft','ArrowRight','ArrowUp','ArrowDown'].includes(e.key)){
   e.preventDefault();x+=e.key==='ArrowLeft'?40:e.key==='ArrowRight'?-40:0;y+=e.key==='ArrowUp'?40:e.key==='ArrowDown'?-40:0;paint();
  }
 });
 listen(img,'load',reset);
 const resize=new ResizeObserver(()=>{if(!initialized)reset();else{const wasFit=Math.abs(scale-fit)<.0001;fit=Math.max(.001,Math.min((v.clientWidth-24)/img.naturalWidth,(v.clientHeight-108)/img.naturalHeight,1));if(wasFit){scale=fit;x=y=0}paint()}});
 resize.observe(v);
 v.__disposeViewer=()=>{resize.disconnect();controller.abort()};
 reset();
};

(() => {
 const viewers=new Set();
 const scan=()=>{
  for(const v of viewers)if(!v.isConnected){v.__disposeViewer?.();viewers.delete(v)}
  document.querySelectorAll('[data-image-viewer]').forEach(v=>{if(!viewers.has(v)){viewers.add(v);window.cockdexImageViewer(v)}});
 };
 scan();new MutationObserver(scan).observe(document.body,{childList:true,subtree:true});
})();
(() => {
 if (window.__cockdexFolds) return;
 window.__cockdexFolds=true;
// Keep the disclosure out of layout unless the actual text exceeds two lines.
{
 const selector='.peerRow > .peerText,.peerRow > .plain';
 const check=text=>{
  if(!text.isConnected||!text.clientWidth)return;
  const row=text.closest('.peerRow');
  const line=parseFloat(getComputedStyle(text).lineHeight);
  row?.toggleAttribute('data-foldable',text.scrollHeight>line*2+1);
 };
 const watcher=new ResizeObserver(batch=>batch.forEach(e=>check(e.target)));
 const watch=node=>{
  if(node.nodeType!==1)return;
  if(node.matches(selector)){watcher.observe(node);check(node)}
  node.querySelectorAll(selector).forEach(t=>{watcher.observe(t);check(t)});
 };
 watch(document.body);
 new MutationObserver(batch=>{
  for(const e of batch){
   if(e.type==='characterData'){if(e.target.parentElement?.matches(selector))check(e.target.parentElement);continue}
   e.addedNodes.forEach(watch);
   if(e.target.matches?.(selector))check(e.target);
  }
 }).observe(document.body,{childList:true,subtree:true,characterData:true});
}

 // Only animate navigation. Streaming edits and quota refreshes keep their scroll position.
 let currentPane, currentRoute;
 const onRoute=()=>{
  const pane=document.querySelector('main > section[data-route]:not(.chatHidden),main > .visiblePage > section[data-route]');
  const route=pane?.dataset.route;
  if(!pane || (pane===currentPane && route===currentRoute))return;
  currentPane=pane;currentRoute=route;
  if(!reduce.matches && !pane.classList.contains('chatPane')) pane.animate([{opacity:.45},{opacity:1}],
   {duration:190,easing:'cubic-bezier(.2,.75,.3,1)'});
 };
 const reduce=matchMedia('(prefers-reduced-motion: reduce)');
 const root=document.querySelector('main');
 if(root){
  new MutationObserver(onRoute).observe(root,{childList:true});
  for (const slot of root.querySelectorAll('.dashboardSlot')) new MutationObserver(onRoute).observe(slot,{attributes:true,attributeFilter:['class']});
  new MutationObserver(onRoute).observe(root,{subtree:true,attributes:true,attributeFilter:['data-route']});
  onRoute();
  // A compacted page can have no scroll range at all. Measure the rendered group heights.
  const panes='.stream,.agentStream';
  const fill=p=>{
   if(p?.isConnected && p.clientHeight && p.scrollHeight<=p.clientHeight+1 &&
      p.querySelector(':scope > .olderEdge[data-page]') && !p.querySelector(':scope > .newerEdge'))
    p.dispatchEvent(new Event('scroll'));
  };
  const sizes=new ResizeObserver(entries=>entries.forEach(e=>fill(e.target)));
  const track=p=>{if(p.matches?.(panes))sizes.observe(p);p.querySelectorAll?.(panes).forEach(t=>sizes.observe(t))};
  track(root);
  new MutationObserver(batch=>{
   const changed=new Set();
   for(const e of batch){
    e.addedNodes.forEach(track);
    const p=e.target.closest?.(panes);
    if(p)changed.add(p);
   }
   changed.forEach(fill);
  }).observe(root,{subtree:true,childList:true,attributes:true,attributeFilter:['data-page','aria-busy']});
  root.addEventListener('transitionend',e=>{if(e.propertyName==='grid-template-rows')fill(e.target.closest(panes))});
 }
 let clear=()=>{};
 document.addEventListener('click',event=>{
  const btn=event.target.closest('button[aria-expanded],summary');
  if (!btn) return;
  const box=btn.closest('.activity,.steps,.peerRow,details');
  const pane=btn.closest('.stream,.agentStream,.sessionChat,.prefScroll,.sheetRows');
  if (!box || !pane) return;
  const before=box.getBoundingClientRect().height, y=btn.getBoundingClientRect().top;
  clear();
  let raf, timer, anim, done=false;
  const anchor=()=>{
    if(!btn.isConnected || done) return;
    const dy=btn.getBoundingClientRect().top-y;
    if(Math.abs(dy)>.5) pane.scrollTop+=dy;
  };
  const stop=()=>{
    done=true; box.removeEventListener("load",retarget,true); observer.disconnect(); resize.disconnect();
    clearTimeout(timer);cancelAnimationFrame(raf);
    anim?.cancel(); box.style.removeProperty('overflow');
    for(const e of ['wheel','touchstart','keydown','pointerdown']) pane.removeEventListener(e,stop);
  };
  clear=stop;
  let target=before;
  const retarget=()=>{
    if(done||!box.isConnected)return;
    const start=anim?.playState==='running'?box.getBoundingClientRect().height:target;
    anim?.cancel();
    target=box.getBoundingClientRect().height;
    if(!reduce.matches && Math.abs(target-start)>1){
      box.style.overflow='clip';
      anim=box.animate([{height:start+'px'},{height:target+'px'}],{duration:190,easing:'cubic-bezier(.2,.75,.3,1)'});
      anim.onfinish=()=>{box.style.removeProperty('overflow');anchor()};
    }else box.style.removeProperty('overflow');
    anchor();
    cancelAnimationFrame(raf);raf=requestAnimationFrame(anchor);
  };
  const resize=new ResizeObserver(anchor);
  resize.observe(box);
  // Output, diffs and agent rows arrive after the click. Keep tracking
  // their intrinsic height through subsequent commits and image loads.
  const observer=new MutationObserver(retarget);
  observer.observe(box,{attributes:true,attributeFilter:['aria-expanded','open'],characterData:true,childList:true,subtree:true});
  box.addEventListener('load',retarget,true);
  for(const e of ['wheel','touchstart','keydown','pointerdown']) pane.addEventListener(e,stop,{once:true,passive:true});
  timer=setTimeout(stop,12000);
 },true);
})();

(()=>{
 const grip=document.querySelector('.railGrip');
 if(!grip)return;
 const rail=grip.parentElement,main=rail.parentElement,input=grip.querySelector('input');
 let start=null;
 const direction=()=>main.dataset.side==='right'?-1:1;
 const clamp=w=>Math.round(Math.max(244,Math.min(w,640,main.clientWidth-410)));
 const save=w=>{input.value=String(w);input.dispatchEvent(new Event('input',{bubbles:true}))};
 grip.onpointerdown=e=>{
  if(e.button!==0||start)return;
  e.preventDefault();grip.setPointerCapture(e.pointerId);
  start={id:e.pointerId,x:e.clientX,w:rail.getBoundingClientRect().width};
  main.classList.add('resizing');
 };
 grip.onpointermove=e=>{
  if(start?.id!==e.pointerId)return;
  main.style.setProperty('--drag-width',clamp(start.w+direction()*(e.clientX-start.x))+'px');
 };
 grip.onlostpointercapture=e=>{
  if(start?.id!==e.pointerId)return;
  const width=clamp(rail.getBoundingClientRect().width);start=null;
  main.style.setProperty('--rail-request',width+'px');main.style.removeProperty('--drag-width');
  main.classList.remove('resizing');save(width);
 };
 grip.ondblclick=()=>save(0);
 grip.onkeydown=e=>{
  if(['ArrowLeft','ArrowRight'].includes(e.key)){
   e.preventDefault();save(clamp(rail.offsetWidth+direction()*(e.key==='ArrowRight'?16:-16)));
  }else if(e.key==='Home')save(0);
 };
})();

// Use the same dispatcher as the button, without treating an empty Enter as Stop.
document.addEventListener('keydown',e=>{
 if(e.key!=='Enter'||e.shiftKey||e.isComposing||e.keyCode===229||e.defaultPrevented||
    !e.target.matches?.('.composer > textarea'))return;
 e.preventDefault();
 const composer=e.target.parentElement, send=composer.querySelector('.actions .send');
 if(!e.repeat && send?.dataset.draft==='true' && !send.disabled &&
    (e.target.value.trim()||composer.querySelector('.attachment,.quoteItem')))send.click();
},true);

// Sample the current interpolated height before changing the panel. Measure the
// new natural height in the same microtask as the DOM commit, before paint.
document.addEventListener('click',e=>{
 const tab=e.target.closest?.('.prefTabs [role=tab]');
 if(!tab||tab.getAttribute('aria-selected')==='true')return;
 const dialog=tab.closest('.prefDialog'), from=dialog.getBoundingClientRect().height;
 const observer=new MutationObserver(()=>{
  if(tab.getAttribute('aria-selected')!=='true')return;
  observer.disconnect();clearTimeout(deadline);
  dialog._resizeTabs?.cancel();
  dialog.querySelector('.prefScroll').scrollTop=0;
  const to=dialog.getBoundingClientRect().height;
  if(Math.abs(from-to)>1&&!matchMedia('(prefers-reduced-motion: reduce)').matches)
   dialog._resizeTabs=dialog.animate([{height:from+'px'},{height:to+'px'}],{duration:220,easing:'cubic-bezier(.2,.75,.3,1)'});
 });
 observer.observe(tab,{attributes:true,attributeFilter:['aria-selected']});
 const deadline=setTimeout(()=>observer.disconnect(),1500);
},true);

// Win+V can restore the old system clipboard before a native reader runs.
// Snapshot the image from the paste event while it still belongs to this chat.
// Some Windows clipboard owners only expose registered PNG + CF_BITMAP.
 // WebView2 may publish no File, or suppress the paste event entirely.
const pasteWait=new WeakMap();
document.addEventListener('keydown',e=>{
 const box=e.target;
 if(!(e.ctrlKey||e.metaKey)||e.altKey||e.key.toLowerCase()!=='v'||e.repeat||!box.matches?.('.composer > textarea')||box.readOnly)return;
 clearTimeout(pasteWait.get(box));
 pasteWait.set(box,setTimeout(()=>{
  if(box.isConnected&&document.activeElement===box)box.parentElement.querySelector('.pasteFiles')?.click();
 },170));
},true);
document.addEventListener('input',e=>{if(e.inputType==='insertFromPaste')clearTimeout(pasteWait.get(e.target))},true);
document.addEventListener('paste',e=>{
 const box=e.target, clipboard=e.clipboardData;
 if(!box.matches?.('.composer > textarea')||!clipboard||box.readOnly)return;
 clearTimeout(pasteWait.get(box));
 const files=Array.from(clipboard.files||[]);
 if(!files.length)for(const item of clipboard.items||[]){const f=item.kind==='file'&&item.getAsFile();if(f)files.push(f)}
 if(!files.length&&Array.from(clipboard.types||[]).some(t=>t.startsWith('text/')))return;
 e.preventDefault();
 const composer=box.parentElement, paste=composer.querySelector('.pasteFiles');
 if(!paste||paste.disabled)return;
 if(files.length!==1||!files[0].type.startsWith('image/')){paste.click();return}
 const reader=new FileReader(), field=composer.querySelector('.pasteImage');
 composer.dataset.pasting='true';
 reader.onloadend=()=>{
  delete composer.dataset.pasting;
  if(!field.isConnected)return;
  if(!reader.result){paste.click();return}
  // Avoid handing a whole screenshot to a single desktop form event.
  const data=reader.result, size=8192;
  for(let i=0;i<data.length;i+=size){
   field.value=i+':'+data.slice(i,i+size);
   field.dispatchEvent(new Event('input',{bubbles:true}));
  }
  field.value='end:'+data.length;
  field.dispatchEvent(new Event('input',{bubbles:true}));
  field.value='';
 };
 reader.readAsDataURL(files[0]);
},true);
document.addEventListener('click',e=>{
 if(e.target.closest?.('.composer[data-pasting] .send')){e.preventDefault();e.stopImmediatePropagation()}
},true);

for(const type of ['dragover','dragleave','drop'])document.addEventListener(type,e=>{
 const pane=document.querySelector('.chatPane');
 if(!pane)return;
 if(type==='dragover'&&pane.contains(e.target)&&pane.querySelector('.composer')){
  e.preventDefault();pane.classList.add('dragging');
  clearTimeout(pane._leave);pane._leave=setTimeout(()=>pane.classList.remove('dragging'),220);
 }else if(type==='drop'||!pane.contains(e.relatedTarget))pane.classList.remove('dragging');
},true);

document.addEventListener('click',e=>{
 const tile=e.target.closest?.('button.videoPreview');if(!tile)return;
 const src=tile.querySelector('video')?.src;
 if(!src){tile.dataset.openWhenReady='1';return}
 delete tile.dataset.openWhenReady;
 const modal=document.createElement('dialog');modal.className='clipDialog';
 const player=document.createElement('video');player.src=src;player.controls=true;player.playsInline=true;player.autoplay=true;
 const bar=document.createElement('div');bar.className='videoHeading';
 const label=document.createElement('span');label.textContent=tile.title;
 const make=(text,title,fn)=>{const b=document.createElement('button');b.type='button';b.textContent=text;b.title=title;b.setAttribute('aria-label',title);b.onclick=fn;return b};
 const close=()=>{if(modal.dataset.closing)return;modal.dataset.closing='1';player.pause();modal.animate([{opacity:1},{opacity:0}],{duration:145}).finished.then(()=>modal.close())};
 const speed=make('1×','Tốc độ phát',()=>{const rates=[.5,1,1.25,1.5,2];player.playbackRate=rates[(rates.indexOf(player.playbackRate)+1)%rates.length]});
 player.onratechange=()=>speed.textContent=player.playbackRate+'×';
 bar.append(label,make('−10s','Lùi 10 giây',()=>player.currentTime=Math.max(0,player.currentTime-10)),make('+10s','Tiến 10 giây',()=>player.currentTime+=10),speed,make('×','Đóng video',close));
 modal.oncancel=e=>{e.preventDefault();close()};modal.onclick=e=>{if(e.target===modal)close()};
 modal.onclose=()=>{player.pause();player.removeAttribute('src');player.load();modal.remove()};
 modal.append(player,bar);document.querySelector('main').append(modal);modal.showModal();
 modal.animate([{opacity:0},{opacity:1}],{duration:170});player.play().catch(()=>{});
},true);
document.addEventListener('loadeddata',e=>{
 const tile=e.target.closest?.('.videoPreview');if(tile?.dataset.openWhenReady)tile.click();
},true);
