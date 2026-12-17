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
const count=()=>document.querySelectorAll('article,.routingNotice').length;
if(!await until(()=>count()===57))return "tail";
if(document.querySelectorAll("nav button").length!==2)return "filter";
if(!one('.routingNotice svg')||!one('.routingNotice')?.textContent.includes('Đã đổi tài khoản')||one('.routingNotice .md'))return 'routing notice';
if(!one('.md table')||document.body.textContent.includes('PRIVATE_TEST'))return 'markdown';
if(!await until(()=>one('.historyPhoto')&&one('.historyFile')?.textContent.includes('Hello.txt')))return 'history files';
if(document.querySelectorAll('.prefDialog [role=switch][aria-checked=true]').length!==3)return 'initial choices';
one('.setupActions button').click();
if(!await until(()=>!one('.setupActions')))return 'portable first launch';
one('.railToggle').click();
if(!await until(()=>one('main').dataset.rail==='small'))return 'collapse sidebar';
one('.railToggle').click();
if(!await until(()=>one('main').dataset.rail==='wide'))return 'pin sidebar';
const pair=one('.pairing-toggle');
if(!pair?.querySelector('svg.foldIcon')||pair.getBoundingClientRect().right>one('.prefOpen').getBoundingClientRect().left-5)return 'pairing hit areas';
pair.click();
if(!await until(()=>one('.pairing-panel')&&pair.getAttribute('aria-expanded')==='true'))return 'pairing expand';
pair.click();
if(!await until(()=>!one('.pairing-panel')&&pair.getAttribute('aria-expanded')==='false'))return 'pairing fold';
one('.prefOpen').click();
if(!await until(()=>one('.prefRow[role=switch]')))return 'settings';
if(one('.prefRow[role=switch]').getAttribute('aria-checked')!=='false')return 'desktop default';
if(!await until(()=>one('.retryLog summary')))return 'recovery history';
one('.retryLog summary').click();
const pref=one('.prefDialog'),closePrefs=one('.prefHeader button'),closeY=closePrefs.getBoundingClientRect().top;
pref.scrollTop=pref.scrollHeight;
if(Math.abs(closePrefs.getBoundingClientRect().top-closeY)>1)return 'settings close scrolled away';
pref.scrollTop=0;
if(!await until(()=>one('.retryLog[open] .retryItem strong')?.textContent==='Chat 0'&&one('.retryItem[data-state=tool_stall] > span')?.textContent.includes('45 phút')&&one('.retryItem[data-state=submitted] > span')?.textContent.includes('biên nhận')))return 'recovery details';
one('.prefRow[role=switch]').click();
one('.prefShade').click();
if(!await until(()=>!one('.prefShade')))return 'dismiss during settings save';
one('.prefOpen').click();
if(!await until(()=>one('.prefRow[role=switch]')?.getAttribute('aria-checked')==='true'))return 'settings change';
one('.prefShade').click();if(!await until(()=>!one('.prefShade')))return 'settings backdrop';
one('.inspect').click();
if(!await until(()=>one('.sheetRow')?.textContent.includes('Ada')))return 'agent name';
one('.sheetRow').click();
const child=()=>one('.agentStream');
if(!await until(()=>child()?.textContent.includes('Parent note 84')&&child().textContent.includes('Chat cha')&&one('.agentStream .historyPhoto')))return 'agent history';
if(one('.agentStream .peerName')?.textContent!=='Chat 0'||one('.agentStream .gallery')?.closest('article')?.querySelector('.peerFold'))return 'parent identity';
if(one('.agentStream strong')?.textContent!=='Child'||child().textContent.includes('Parent note 0'))return 'agent tail';
one('.agentStream .operation').click();
if(!await until(()=>one('.agentStream .diff .add')?.textContent==='+newChild'&&one('.agentStream .diff .del')?.textContent==='-oldChild'))return 'agent patch';
one('.agentStream .historyPhoto').click();
if(!await until(()=>one('.agentStream .zoom img')?.naturalWidth===3))return 'agent zoom';
one('.agentStream .zoom').click();
if(!await until(()=>!one('.agentStream .zoom')&&one('.agentStream .historyPhoto img').naturalWidth===3))return 'agent zoom close';
// Measure the same row relative to its own scroller. Both the sheet and
// the operation inside the row have independent entrance transforms.
const rowTop=()=>one('.agentStream .operation').closest('.toolBlock').getBoundingClientRect().top-child().getBoundingClientRect().top;
for(const anim of document.getAnimations())if(Number.isFinite(anim.effect.getTiming().iterations))anim.finish();
child().dispatchEvent(new WheelEvent('wheel',{deltaY:-200,bubbles:true}));
child().scrollTop=-child().scrollHeight; const anchorBeforeLoad=rowTop();
if(!await until(()=>child().textContent.includes('Parent note 0')&&!one('.agentStream .olderEdge')))return 'agent paging';
if(!await until(()=>Math.abs(rowTop()-anchorBeforeLoad)<=2))return 'agent scroll anchor '+anchorBeforeLoad+' → '+rowTop();
if(!one('.agentStream .diff .add')||child().scrollWidth>child().clientWidth+1||document.querySelectorAll('.agentStream article').length!==87)return 'agent continuity';
one('.requestStop').click();
if(!await until(()=>one('.confirmStop')))return 'agent stop confirmation';
one('.cancelStop').click();
if(!await until(()=>one('.requestStop')))return 'agent stop cancel';
one('.sheetBar button').click();if(!await until(()=>one('.sheetTabs')))return 'agent back';
for(const [i,value] of [[1,'Daily'],[2,'504'],[3,'Goal fixture']]){
document.querySelectorAll('.sheetTabs button')[i].click();
if(!await until(()=>one('.sheetRow')?.textContent.includes(value)))return 'tab '+i;
}
one('.sheetShade').click();if(!await until(()=>!one('.sheet')))return 'dismiss';
one('.historyPhoto').click();
if(!await until(()=>one('.zoom img')?.naturalWidth===3))return 'history zoom';
one('.zoom').click();
one('.groupToggle').click();
if(!await until(()=>document.querySelectorAll('.operation').length===3))return 'steps';
for(const b of document.querySelectorAll('.operation'))b.click();
if(!await until(()=>one('.diff .add')&&one('.diff .del')&&one('.photo img')&&one('.result')?.textContent==='result-ok'))return 'tool presentation';
// Synthetic clicks can all finish in one frame. Finish disclosure motion before
// scrolling, as a real pointer or wheel gesture would.
one('.stream').dispatchEvent(new WheelEvent('wheel',{bubbles:true}));
one('.stream').scrollTop=-one('.stream').scrollHeight;
if(!await until(()=>count()===83))return "older "+JSON.stringify([count(),one(".stream").scrollTop,one(".stream").scrollHeight,one(".stream").clientHeight]);
if(!await until(()=>one('.offlineDraft')&&one('.composer textarea')))return 'offline composer';
if(!await until(()=>one('.contextUse')?.dataset.usage==='50%'&&one('.contextRing')&&!one('.contextUse').disabled))return 'saved context';
one('.contextUse').click();
if(!await until(()=>one('.composer .popover')?.textContent.includes('100000 / 200000')))return 'context snapshot';
one('.contextUse').click();
const offline=one('.composer textarea');
offline.value='Offline note';offline.dispatchEvent(new Event('input',{bubbles:true}));
if(!await until(()=>one('.send').disabled&&one('.models').disabled&&!offline.disabled))return 'offline controls';
one('.find').click();if(!await until(()=>one('section input')))return 'search toggle';const search=one('section input');
for(const value of ["d","du","duo","duong","duong d"]){search.value=value;search.dispatchEvent(new Event("input",{bubbles:true}));await new Promise(r=>setTimeout(r,20))}
search.value="duong den";search.dispatchEvent(new Event("input",{bubbles:true}));
if(!await until(()=>count()===1&&one('.context')&&one('.searchHit mark')?.textContent==='Đường đến'))return "accent";
one('.context').click();
if(!await until(()=>{
 const hit=one('.locator+article'),area=one('.stream').getBoundingClientRect();
 if(!hit?.textContent.includes('Đường đến')||count()!==36||!one('.stream>.pageEdge'))return false;
 const rect=hit.getBoundingClientRect();
 return rect.top>=area.top&&rect.bottom<=area.bottom&&one('.stream').textContent.includes('Tin 6');
}))return "context "+JSON.stringify([count(),one(".locator+article")?.getBoundingClientRect(),one(".stream").getBoundingClientRect(),one(".stream").scrollTop]);
one('section>.older').click();
if(!await until(()=>one('.context')&&count()===1))return "back";
search.value="no match";search.dispatchEvent(new Event("input",{bubbles:true}));
if(!await until(()=>one('.stream p')?.textContent.includes('Không tìm thấy')))return "no hit";
one('nav button:last-child').click();
if(!await until(()=>count()===1&&one('article').textContent.includes('second')))return "switch";
if(one('section').scrollWidth>one('section').clientWidth)return "overflow";
if(!await until(()=>one('.composer textarea')?.value===''))return 'draft isolation';
one('nav button:first-child').click();
if(!await until(()=>one('.composer textarea')?.value==='Offline note'))return 'offline draft restore';
one('nav button:last-child').click();
if(!await until(()=>one('.send')?.title==='Tiếp tục goal'))return 'ready';
one('.send').click();
if(!await until(()=>one('.send')?.title==='Gửi'&&one('.send').disabled))return 'goal';
one('.models').click();
if(!await until(()=>one('.modelRow button')))return 'catalog';
one('.modelRow button').click();
if(!await until(()=>one('.models')?.textContent.includes('Medium')))return 'configure';
one('.addImage').click();
if(!await until(()=>one('.thumb img')?.naturalWidth>0&&!one('.remove').disabled))return 'image';
one('.thumb').click();
if(!await until(()=>one('.zoom img')?.naturalWidth===3))return 'zoom';
one('.zoom').click();
one('.remove').click();
if(!await until(()=>!one('.attachment')&&!one('.zoom')))return 'remove';
one('.addFile').click();
if(!await until(()=>one('.filename')?.textContent.includes('Ghi chú')&&!one('.remove').disabled))return 'file';
one('nav button:first-child').click();
if(!await until(()=>one('nav button:first-child.current')&&one('.addFile')&&!one('.attachment')))return 'cross-chat';
one('nav button:last-child').click();
if(!await until(()=>one('.filename')))return 'draft restore';
one('.remove').click();
if(!await until(()=>!one('.attachment')))return 'remove file';
const mac=/Mac/.test(navigator.platform);
one('textarea').dispatchEvent(new KeyboardEvent('keydown',{ctrlKey:!mac,metaKey:mac,key:'v',code:'KeyV',bubbles:true,cancelable:true}));
if(!await until(()=>document.querySelectorAll('.attachment').length===2&&!one('.send').disabled))return 'paste files';
const chip=one('.remove').getBoundingClientRect(),tray=one('.attachments').getBoundingClientRect();
if(chip.top<tray.top||chip.right>tray.right)return 'clipped remove';
async function enter(text){
 const box=one('textarea');box.value=text;box.dispatchEvent(new Event("input",{bubbles:true}));
 await new Promise(r=>setTimeout(r,120));if(!await until(()=>!one('.send').disabled&&one('.send').title==='Gửi'))return false;
 one('.send').click();one('.send').click();return true
}
if(!await enter('Xin chào')||!await until(()=>one('.send')?.title==='Dừng'))return 'send';
one('.send').click();
if(!await until(()=>one('.send')?.title==='Gửi'&&one('.send').disabled))return 'stop';
if(!await enter('/compact')||!await until(()=>one('textarea').value===''))return 'compact';
if(!await enter('lost')||!await until(()=>one('.warning')&&one('.send').disabled&&one('textarea').value==='lost'))return 'lost';
if(!one('.overview')?.textContent.includes('62.5%'))return 'missing quota overview';
for(const tab of document.querySelectorAll('.destinations button')){
 tab.click();
 if(!await until(()=>one('.accountPage h1')?.textContent===(tab.textContent.trim()==='Phiên'?'Các phiên':tab.textContent.trim())))return 'page '+tab.textContent+' '+one('.accountPage h1')?.textContent;
 if(one('.accountPage').scrollWidth>one('.accountPage').clientWidth+1)return 'page overflow';
}
one('.accountPageHeader button').click();
if(!await until(()=>!one('.accountPage')))return 'back from statistics';
one('aside .shrink').click();
if(!await until(()=>one('.minirows strong')?.textContent==='Chat 0' && document.querySelectorAll('.minirows strong').length===2 && one('.meters')?.textContent.includes('62.5%') && !one('.meters')?.textContent.includes('tok/s') && one('.meters')?.textContent.includes('325%')))return 'mini '+JSON.stringify([one('.mini')?.textContent,one('main')?.dataset.mini,one('aside .shrink')?.disabled]);
if(one('.mini .incomplete')||one('.minirows>div>span:first-child'))return 'PiP status layout';
{
 const panel=one('.mini'),box=one('.minirows');
 if(box.offsetWidth<panel.clientWidth-1||box.offsetTop+box.offsetHeight<panel.clientHeight-1)return 'inset PiP list';
 panel.style.setProperty('--alpha','0%');
 for(let n=panel;n;n=n.parentElement)if(!['transparent','rgba(0, 0, 0, 0)'].includes(getComputedStyle(n).backgroundColor)&&!getComputedStyle(n).backgroundColor.endsWith(', 0)')&&!getComputedStyle(n).backgroundColor.endsWith(' / 0)'))return 'opaque '+n.tagName+' '+getComputedStyle(n).backgroundColor;
 panel.style.setProperty('--alpha','88%');
}
one('.pipSettings').click();
if(!await until(()=>one('#opacity')?.value==='88'))return 'default alpha';
const range=one('#opacity');range.value='67';
for(const type of ['input','change'])range.dispatchEvent(new Event(type,{bubbles:true}));
if(!await until(()=>one('.mini').style.getPropertyValue('--alpha').trim()==='67%'))return 'change alpha';
one('.restore').click();
if(!await until(()=>!one('.mini') && one('textarea')?.value==='lost'))return 'restore draft';
one('aside .shrink').click();
if(!await until(()=>one('.pipSettings')))return 'reopen pip';
one('.pipSettings').click();
if(!await until(()=>one('#opacity')?.value==='67'))return 'stored alpha';
return "pass";
