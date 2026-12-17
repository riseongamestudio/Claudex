(() => {
 if (window.__cockdexFolds) return;
 window.__cockdexFolds=true;
 const reduce=matchMedia('(prefers-reduced-motion: reduce)');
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
    done=true; observer.disconnect(); resize.disconnect();
    clearTimeout(timer);cancelAnimationFrame(raf);
    anim?.cancel(); box.style.removeProperty('overflow');
    for(const e of ['wheel','touchstart','keydown','pointerdown']) pane.removeEventListener(e,stop);
  };
  clear=stop;
  const resize=new ResizeObserver(anchor);
  const observer=new MutationObserver(()=>{
    observer.disconnect();
    const after=box.getBoundingClientRect().height;
    if(!reduce.matches && Math.abs(after-before)>1){
      box.style.overflow='clip';
      anim=box.animate([{height:before+'px'},{height:after+'px'}],{duration:185,easing:'cubic-bezier(.2,.75,.3,1)'});
      anim.onfinish=()=>{box.style.removeProperty('overflow');anchor()};
    }
    anchor();resize.observe(box);
    raf=requestAnimationFrame(anchor);
  });
  observer.observe(box,{attributes:true,attributeFilter:['aria-expanded','open'],childList:true,subtree:true});
  for(const e of ['wheel','touchstart','keydown','pointerdown']) pane.addEventListener(e,stop,{once:true,passive:true});
  timer=setTimeout(stop,1600);
 },true);
})();
