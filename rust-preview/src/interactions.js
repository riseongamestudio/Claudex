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
  if(!reduce.matches && !pane.classList.contains('chatPane')) pane.animate([{opacity:.35,transform:'translateY(7px)'},{opacity:1,transform:'none'}],
   {duration:190,easing:'cubic-bezier(.2,.75,.3,1)'});
 };
 const reduce=matchMedia('(prefers-reduced-motion: reduce)');
 const root=document.querySelector('main');
 if(root){
  new MutationObserver(onRoute).observe(root,{childList:true});
  for (const slot of root.querySelectorAll('.dashboardSlot')) new MutationObserver(onRoute).observe(slot,{attributes:true,attributeFilter:['class']});
  new MutationObserver(onRoute).observe(root,{subtree:true,attributes:true,attributeFilter:['data-route']});
  onRoute();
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
