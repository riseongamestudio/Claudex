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
  const pane=document.querySelector('main > section[data-route]:not(.chatHidden)');
  const route=pane?.dataset.route;
  if(!pane || (pane===currentPane && route===currentRoute))return;
  currentPane=pane;currentRoute=route;
  if(!reduce.matches) pane.animate([{opacity:.35,transform:'translateY(7px)'},{opacity:1,transform:'none'}],
   {duration:190,easing:'cubic-bezier(.2,.75,.3,1)'});
 };
 const reduce=matchMedia('(prefers-reduced-motion: reduce)');
 const root=document.querySelector('main');
 if(root){
  new MutationObserver(onRoute).observe(root,{childList:true});
  new MutationObserver(onRoute).observe(root,{subtree:true,attributes:true,attributeFilter:['data-route']});
  onRoute();
 }
 let clear=()=>{};
 document.addEventListener('click',event=>{
  const btn=event.target.closest('button[aria-expanded],summary');
  if (!btn) return;
  const box=btn.closest('.activity,.steps,.peerRow,details');
  const pane=btn.closest('.stream,.agentStream,.prefDialog,.sheetRows');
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
