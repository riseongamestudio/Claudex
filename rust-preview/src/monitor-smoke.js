const one=s=>document.querySelector(s);
// Hidden WebKit windows throttle timers. React to DOM changes immediately,
// and keep a bounded fallback for image decoding and property-only updates.
const until=async f=>{
  if(f())return true;
  return new Promise((resolve,reject)=>{
    const done=(value,error)=>{observer.disconnect();clearInterval(poll);clearTimeout(limit);document.removeEventListener('load',check,true);if(error)reject(error);else resolve(value)};
    const check=()=>{try{if(f())done(true)}catch(error){done(false,error)}};
    const observer=new MutationObserver(check);
    observer.observe(document.body,{subtree:true,childList:true,attributes:true,characterData:true});
    document.addEventListener('load',check,true);
    const poll=setInterval(check,80),limit=setTimeout(()=>done(false),6000);
  });
};
if(!await until(()=>one('.minirows strong')?.textContent==='Chat 1' && document.querySelectorAll('.minirows strong').length===2 && one('.meters')?.textContent.includes('62.5%') && !one('.meters')?.textContent.includes('tok/s') && one('.meters')?.textContent.includes('325%')))return 'mini '+JSON.stringify([one('.mini')?.textContent,one('main')?.dataset.mini,one('aside .shrink')?.disabled]);
if(one('.mini .incomplete')||one('.minirows>div>span:first-child'))return 'PiP status layout';
{
 const panel=one('.mini'),box=one('.minirows');
 if(Math.abs(box.clientHeight-6-4*box.firstElementChild.offsetHeight)>1)return 'four rows '+JSON.stringify([box.clientHeight,box.firstElementChild.offsetHeight,innerHeight]);
 if(box.offsetWidth<panel.clientWidth-1||box.getBoundingClientRect().bottom<panel.getBoundingClientRect().bottom-1)return 'inset PiP list';
 panel.style.setProperty('--monitor-alpha','0%');
 for(let n=panel;n;n=n.parentElement)if(!['transparent','rgba(0, 0, 0, 0)'].includes(getComputedStyle(n).backgroundColor)&&!getComputedStyle(n).backgroundColor.endsWith(', 0)')&&!getComputedStyle(n).backgroundColor.endsWith(' / 0)'))return 'opaque '+n.tagName+' '+getComputedStyle(n).backgroundColor;
 panel.style.setProperty('--monitor-alpha','20%');
}
one('.pipSettings').click();
if(!await until(()=>one('#opacity')?.value==='20'&&one('#blur')?.value==='100'&&!one('.opacityPanel').inert&&one('.opacityPanel').getAttribute('aria-hidden')==='false'))return 'default alpha';
if(!one('#blur')||one('.opacityPanel').scrollHeight>one('.opacityPanel').clientHeight+1)return 'blur layout';
const range=one('#opacity');range.value='67';
for(const type of ['input','change'])range.dispatchEvent(new Event(type,{bubbles:true}));
if(!await until(()=>one('.mini').style.getPropertyValue('--monitor-alpha').trim()==='67%'))return 'change alpha';
const blur=one('#blur');
blur.value='35';blur.dispatchEvent(new Event('input',{bubbles:true}));
if(!await until(()=>one('label[for=blur] b')?.textContent==='35px'))return 'blur slider';
// A disposable WebView2 smoke window may not expose a native compositor
// backdrop. The product must state that limitation instead of pretending the
// slider is a Gaussian effect. The CSS radius/alpha separation is still
// checked above.
if(navigator.userAgent.includes('Windows')&&one('.opacityPanel small')&&
   !one('.opacityPanel small').textContent.includes('chưa hỗ trợ'))return 'blur capability notice';

one('.opacityPanel button').click();
if(!await until(()=>one('#blur').value==='100'&&one('#opacity').value==='20'&&one('.mini').style.getPropertyValue('--monitor-alpha').trim()==='20%'))return 'restore defaults';
return "pass";
