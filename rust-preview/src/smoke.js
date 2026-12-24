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
    const poll=setInterval(check,80),limit=setTimeout(()=>done(false),12000);
  });
};
if(window.reopenOnly){
 if(!await until(()=>one('.composer > textarea')?.value==='Offline note'&&one('.attachment .thumb img')?.naturalWidth>0&&one('.filename')?.textContent.includes('Ghi chú')))return 'persisted text/image/file missing '+JSON.stringify([one('.composer > textarea')?.value,one('.attachment .thumb img')?.naturalWidth,one('.filename')?.textContent,one('.quoteTray')?.textContent]);
 if(document.querySelectorAll('.quoteItem').length!==2||one('.quotePair textarea').value!=='Edited reply')return 'quote restore';
 one('.quoteItem button:last-child').click();if(document.querySelectorAll('.quoteItem').length!==1)return 'quote remove';
 one('nav button:last-child').click();
 if(!await until(()=>!one('.quoteItem')&&one('.composer > textarea')?.value==='lost'&&!one('.attachment')))return 'second draft isolation';
 return 'pass';
}
const count=()=>document.querySelectorAll('.stream article,.stream .routingNotice').length;
// A full history page may already be available when the fixture is small.
// The contract is that all available rows are rendered without an artificial
// "load older" stop, so accept the minimum initial page rather than an exact
// legacy count.
if(!await until(()=>count()>=57))return "tail";
if(document.querySelectorAll("nav button").length!==2)return "filter";
if(!one('.routingNotice svg')||!one('.routingNotice')?.textContent.includes('Đã đổi tài khoản')||one('.routingNotice .md'))return 'routing notice';
if(!one('.md table')||document.body.textContent.includes('PRIVATE_TEST'))return 'markdown';
if(!await until(()=>one('.stream .historyPhoto')&&one('.stream .historyFile')?.textContent.includes('Hello.txt')))return 'history files';
if(document.querySelectorAll('.prefDialog [role=switch][aria-checked=true]').length!==3)return 'initial choices';
if(one('.stream .videoPreview')){
 one('.stream .videoPreview').scrollIntoView();
 if(!await until(()=>one('.stream .videoPreview video')?.readyState>=2))return 'missing video frame';
 one('.stream .videoPreview').click();
 if(!await until(()=>one('.clipDialog video')?.videoWidth===96))return 'video decode '+one('.videoPreview').textContent;
 const video=one('.clipDialog video');video.muted=true;await video.play();
 if(!await until(()=>video.currentTime>0))return 'video playback';
 window.checkedVideo=true;
 one('.videoHeading button:last-child').click();
 if(!await until(()=>!one('.clipDialog video')))return 'video close';
}
one('.setupActions button').click();
if(!await until(()=>!one('.setupActions')))return 'portable first launch';
one('.railToggle').click();
if(!await until(()=>one('main').dataset.rail==='small'))return 'collapse sidebar';
one('.railToggle').click();
if(!await until(()=>one('main').dataset.rail==='wide'))return 'pin sidebar';
one('.prefOpen').click();
if(!await until(()=>one('.prefTabs button')))return 'settings tabs';
one('.railPlacement').click();
if(!await until(()=>one('main').dataset.side==='right'&&one('aside').getBoundingClientRect().left>300))return 'right sidebar';
one('.railGrip').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowLeft',bubbles:true}));
if(!await until(()=>one('main').style.getPropertyValue('--rail-request').trim().endsWith('px')))return 'resize sidebar';
one('.railGrip').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}));
one('.railPlacement').click();
if(!await until(()=>one('main').dataset.side==='left'&&one('main').style.getPropertyValue('--rail-request').includes('clamp')))return 'reset sidebar';
one('.railToggle').click();
if(!await until(()=>one('main').dataset.rail==='small'))return 'settings collapsed rail';
one('.prefTabs button:last-child').click();
if(!await until(()=>one('.pairing-enable')))return 'phone settings';
await new Promise(r=>setTimeout(r,280));
const pairRect=one('.pairing-enable').getBoundingClientRect();
if(pairRect.width<30||pairRect.height<10||pairRect.top<one('.prefTabs').getBoundingClientRect().bottom||pairRect.bottom>one('.prefDialog').getBoundingClientRect().bottom)return 'phone clipped '+JSON.stringify(pairRect);
one('.railToggle').click();
one('.prefTabs button').click();
if(!await until(()=>one('.prefRow[role=switch]:not(.railPlacement,.monitorInput)')))return 'settings';
if(one('.prefRow[role=switch]:not(.railPlacement,.monitorInput)').getAttribute('aria-checked')!=='false')return 'desktop default';
if(!await until(()=>one('.retryLog summary')))return 'recovery history';
one('.retryLog summary').click();
const pref=one('.prefScroll'),closePrefs=one('.prefHeader button'),closeY=closePrefs.getBoundingClientRect().top;
pref.scrollTop=pref.scrollHeight;
if(Math.abs(closePrefs.getBoundingClientRect().top-closeY)>1)return 'settings close scrolled away';
pref.scrollTop=0;
if(!await until(()=>one('.retryLog[open] .retryItem strong')?.textContent==='Chat 0'&&one('.retryItem[data-state=tool_stall] > span')?.textContent.includes('45 phút')&&one('.retryItem[data-state=submitted] > span')?.textContent.includes('biên nhận')))return 'recovery details';
one('.prefRow[role=switch]:not(.railPlacement,.monitorInput)').click();
one('.prefShade').click();
if(!await until(()=>!one('.prefShade')))return 'dismiss during settings save';
one('.prefOpen').click();
if(!await until(()=>one('.prefRow[role=switch]:not(.railPlacement,.monitorInput)')?.getAttribute('aria-checked')==='true'))return 'settings change';
one('.prefShade').click();if(!await until(()=>!one('.prefShade')))return 'settings backdrop';
const authorLink=one('.stream button.peerName');
if(authorLink?.textContent!=='fixture agent'||authorLink.closest('article').querySelector('.peerText')?.textContent!=='Agent report')return 'sender link';
authorLink.click();
if(!await until(()=>document.activeElement===one('.sheet textarea')&&one('.agentStream')?.textContent.includes('Parent note 84')&&one('.sheetBar')?.textContent.includes('Ada')))return 'sender history';
one('.sheetShade').click();if(!await until(()=>!one('.sheet')))return 'close sender history';
one('.inspect').click();
if(!await until(()=>one('.sheetRow')?.textContent.includes('Ada')))return 'agent name';
one('.agentFind button').click();
if(!await until(()=>one('.agentOptions select')&&document.querySelectorAll('.agentOptions select').length>=5))return 'agent options';
one('.agentFind button').click();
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
one('.stream .historyPhoto').click();
if(!await until(()=>one('.zoom img')?.naturalWidth===3))return 'history zoom';
one('.zoom').click();
one('.groupToggle').click();
if(!await until(()=>document.querySelectorAll('.operation').length===3))return 'steps';
for(const b of document.querySelectorAll('.operation'))b.click();
if(!await until(()=>one('.diff .add')&&one('.diff .del')&&one('.photo img')&&one('.result')?.textContent==='result-ok'))return 'tool presentation';
// A tall window needs to fill itself even when there is no scrollbar.
const tall=one('.stream');
tall.style.setProperty('height','24000px','important');tall.style.setProperty('min-height','24000px','important');
if(!await until(()=>count()===83))return "underfilled history "+JSON.stringify([count(),one(".stream").scrollTop,one(".stream").scrollHeight,one(".stream").clientHeight]);
tall.style.removeProperty("height");tall.style.removeProperty("min-height");
if(!await until(()=>one('.offlineDraft')&&one('.composer textarea')))return 'offline composer';
if(!await until(()=>one('.contextUse')?.dataset.usage==='50%'&&one('.contextRing')&&!one('.contextUse').disabled))return 'saved context';
one('.contextUse').click();
if(!await until(()=>one('.composer .popover')?.textContent.includes('100000 / 200000')))return 'context snapshot';
one('.contextUse').click();
const offline=one('.composer textarea');
offline.value='Offline note';offline.dispatchEvent(new Event('input',{bubbles:true}));
if(!await until(()=>one('.send').disabled&&one('.models').disabled&&!offline.disabled))return 'offline controls';
one('.find').click();if(!await until(()=>one('.chatPane .field input')))return 'search toggle';const search=one('.chatPane .field input');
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
// Regression: selecting another chat must not reset the sidebar viewport.
// Make the tiny fixture list overflow so this verifies real scroll state.
const rail=one('nav'), railButtons=[...document.querySelectorAll('nav button')];
rail.style.height='40px';rail.style.overflow='auto';
railButtons.forEach(b=>b.style.minHeight='80px');
rail.scrollTop=40;
rail.dispatchEvent(new Event('scroll'));
const railTop=rail.scrollTop;
one('nav button:last-child').click();
if(!await until(()=>count()===1&&one('.stream article').textContent.includes('second')))return "switch";
await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
if(Math.abs(rail.scrollTop-railTop)>1)return "sidebar scroll anchor "+railTop+" → "+rail.scrollTop;
// Switching conversations must settle the new reverse-flow stream at its own
// end.  A replaced DOM node can otherwise inherit the previous chat's offset
// and make the user scroll back down on every click.
if(Math.abs(one('.stream').scrollTop)>1)return "switch scroll anchor "+one('.stream').scrollTop;
if(one('.chatPane').scrollWidth>one('.chatPane').clientWidth)return "overflow";
if(!await until(()=>one('.composer textarea')?.value===''))return 'draft isolation';
one('nav button:first-child').click();
if(!await until(()=>document.activeElement===one('.composer textarea')&&one('.composer textarea')?.value==='Offline note'))return 'offline draft restore';
one('nav button:last-child').click();
if(!await until(()=>one('.question-title')?.textContent==='Fixture question'))return 'missing question';
const answer=document.querySelectorAll('.question-option input')[1];
answer.click();
if(!await until(()=>answer.checked&&!one('.question-send').disabled))return 'question selection';
one('.question-send').click();
if(!await until(()=>!one('.native-question')))return 'question receipt '+one('.question-status')?.textContent;
if(!await until(()=>one('.send')?.title==='Tiếp tục goal'))return 'ready';
one('.send').click();
if(!await until(()=>one('.send')?.title==='Gửi'&&one('.send').disabled))return 'goal';
one('.models').click();
if(!await until(()=>one('.modelRow button')))return 'catalog';
if(getComputedStyle(one('.modelPicker')).borderTopWidth!=='0px')return 'model frame';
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
const pasteBox=one('.composer > textarea');pasteBox.focus();
const pasteEvent=files=>{
 const e=new Event('paste',{bubbles:true,cancelable:true});
 Object.defineProperty(e,'clipboardData',{value:{files,types:['Files']}});
 pasteBox.dispatchEvent(e);
};
if(window.localClipboardOnly){
 pasteEvent([]);
 if(!await until(()=>one('.attachment .thumb img')?.naturalWidth>0&&!one('.remove').disabled))return 'local clipboard decode failed';
 one('.remove').click();if(!await until(()=>!one('.attachment')))return 'local cleanup';
 return 'local-clipboard-ok'
}
const canvas=document.createElement('canvas');canvas.width=1080;canvas.height=1920;
const ctx=canvas.getContext('2d');for(let i=0;i<1920;i+=20)ctx.fillText('Screenshot '+i+' □ Ảnh chụp màn hình',12,i);
const png=await new Promise(r=>canvas.toBlob(r,'image/png'));
pasteEvent([new File([png],'image.png',{type:'image/png'})]);
if(!await until(()=>one('.attachment .thumb')&&!one('.remove').disabled))return 'paste image without key '+JSON.stringify([png.size,one('.composer .notice')?.textContent,one('.composer')?.innerText.slice(-160),one('.pasteFiles')?.disabled]);
if(document.activeElement!==pasteBox)return 'paste lost focus';
one('.remove').click();
if(!await until(()=>!one('.attachment')))return 'paste cleanup';
pasteEvent([]);
if(!await until(()=>document.querySelectorAll('.attachment').length===2&&!one('.send').disabled))return 'paste files';
const chip=one('.remove').getBoundingClientRect(),tray=one('.attachments').getBoundingClientRect();
if(chip.top<tray.top||chip.right>tray.right)return 'clipped remove';
async function enter(text){
 const box=one('.composer > textarea');box.value=text;box.dispatchEvent(new Event("input",{bubbles:true}));
 await new Promise(r=>setTimeout(r,120));if(!await until(()=>!one('.send').disabled&&one('.send').title==='Gửi'))return false;
 if(text==='Xin chào'){
  const key=opts=>box.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,cancelable:true,...opts}));
  return key({shiftKey:true})&&key({isComposing:true})&&!key({repeat:true})&&!key({});
 }
 one('.send').click();one('.send').click();return true
}
const excerpt=one('.stream article.mine > div');
if(!excerpt)return 'quote target';
for(let i=0;i<2;i++){
 const r=document.createRange();r.setStart(excerpt.firstChild,0);r.setEnd(excerpt.firstChild,6+i);
 const sel=getSelection();sel.removeAllRanges();sel.addRange(r);document.dispatchEvent(new Event('selectionchange'));
 if(!one('.quoteAction.shown'))return 'reply action';
 one('.quoteAction').click();
 const reply=one('.quoteItem:last-child textarea');if(!reply||document.activeElement!==reply)return 'reply focus';
 reply.value='Answer '+i;reply.dispatchEvent(new Event('input',{bubbles:true}))
}
if(!await enter('Xin chào')||!await until(()=>one('.send')?.title==='Dừng'))return 'send';
if(document.querySelectorAll('.optimistic blockquote').length!==2||one('.quoteItem')||!one('.optimistic')?.textContent.includes('Xin chào'))return 'outgoing lost before history';
one('.send').click();
if(!await until(()=>one('.send')?.title==='Gửi'&&one('.send').disabled))return 'stop';
if(!await enter('/compact')||!await until(()=>one('textarea').value===''&&one('.send').disabled&&!one('.models').disabled))return 'compact';
if(!await enter('lost')||!await until(()=>one('.warning')&&one('.send').disabled&&one('textarea').value==='lost'))return 'lost '+JSON.stringify([one('textarea').value,one('.send').title,!!one('.warning'),one('.send').disabled]);
if(!one('.overview')?.textContent.includes('62.5%'))return 'missing quota overview';
for(const tab of document.querySelectorAll('.destinations button')){
 const x=one('aside').getBoundingClientRect().x;tab.click();
 if(!await until(()=>one('.visiblePage .accountPage h1')?.textContent===(tab.textContent.trim()==='Phiên'?'Các phiên':tab.textContent.trim())))return 'page '+tab.textContent+' '+one('.visiblePage .accountPage h1')?.textContent;
 if(document.documentElement.scrollHeight>innerHeight||Math.abs(one('aside').getBoundingClientRect().x-x)>1)return 'route overflow';
 if(tab.textContent.trim()==='Tài khoản'){
  const panel=()=>one('.visiblePage .disclosure'),toggle=()=>one('.visiblePage .facetButton').click();
  if(!await until(()=>document.querySelectorAll('.visiblePage .accountWorkspace').length===41))return 'account preload';
  toggle();
  if(!await until(()=>panel()?.dataset.open==='true'&&!panel().inert&&panel().querySelector('select[aria-label="Workspace"]')?.options.length>=41))return 'filter open';
  if(!one('.visiblePage .accountWorkspace').textContent.includes('Workshop 0'))return 'workspace label';
  const workspace=panel().querySelector('select[aria-label="Workspace"]');
  workspace.value=Array.from(workspace.options).find(o=>o.text==='Workshop 1').value;
  workspace.dispatchEvent(new Event('change',{bubbles:true}));
  if(!await until(()=>one('.visiblePage .facetButton').textContent.trim()==='Bộ lọc (1)'&&document.querySelectorAll('.visiblePage .accountWorkspace').length===1))return 'workspace filter';
  panel().querySelector('.facetPanel button').click();
  if(!await until(()=>one('.visiblePage .facetButton').textContent.trim()==='Bộ lọc'&&document.querySelectorAll('.visiblePage .accountWorkspace').length===41))return 'clear facets';
  toggle();if(!await until(()=>panel()?.dataset.open==='false'&&panel().inert))return 'filter close';
  one('.visiblePage .requestAction').click();
  if(!await until(()=>one('.visiblePage .logViewport')))return 'request scrollport';
  const log=one('.visiblePage .logViewport'),end=log.getBoundingClientRect().right;
  if(Math.abs(end-log.closest('.accountPageBody').getBoundingClientRect().right)>2||parseFloat(getComputedStyle(log).paddingRight)<8)return 'request scrollbar inset';
  one('.visiblePage .accountPageHeader button').click();if(!await until(()=>one('.visiblePage .requestAction')))return 'account back';
 }
 if(tab.textContent.trim()==='Phiên'){
  const card=()=>Array.from(document.querySelectorAll('.visiblePage .desktopSessionCard')).find(n=>n.querySelector('.sessionOpen')?.textContent==='Chat 0')?.querySelector('.sessionChat');
  if(!await until(card))return 'missing session card';
  card().scrollIntoView({block:'center'});
  if(!await until(()=>card()?.querySelector('.historyFile')))return 'session card '+card().textContent.slice(0,250);
  const pane=card();pane.scrollTop=-pane.scrollHeight;
  if(!await until(()=>pane.parentElement.querySelector('.jump')))return 'card jump missing';
  if(!await until(()=>pane.textContent.includes('Tin 0')&&pane.textContent.includes('Đầu phiên')))return 'card paging '+[pane.scrollTop,pane.scrollHeight,pane.clientHeight,pane.textContent.slice(-80)];
 }
 if(one('.visiblePage .accountPage').scrollWidth>one('.visiblePage .accountPage').clientWidth+1)return 'page overflow';
}
one('.visiblePage .accountPageHeader button').click();
if(!await until(()=>!one('.visiblePage .accountPage')))return 'back from statistics';
const toggle=one('aside .shrink'),beforeSize=[innerWidth,innerHeight].join();
toggle.click();
if(!await until(()=>toggle.getAttribute('aria-pressed')==='true'))return 'monitor enabled';
if(one('.mini')||one('textarea')?.value!=='lost'||beforeSize!==[innerWidth,innerHeight].join())return 'monitor changed main';
if(!await until(()=>document.body.dataset.qaMonitor==='open'))return 'monitor native open';
if(!await until(()=>document.body.dataset.qaMonitor==='tested'))return 'monitor content not ready';
if(!await until(()=>one('.monitorInput')?.getAttribute('aria-checked')==='true'))return 'monitor mouse default';
one('.monitorInput').click();
if(!await until(()=>one('.monitorInput')?.getAttribute('aria-checked')==='false'))return 'monitor mouse off';
await new Promise(r=>setTimeout(r,330));
one('.monitorInput').click();
if(!await until(()=>one('.monitorInput')?.getAttribute('aria-checked')==='true'))return 'monitor mouse on';
await new Promise(r=>setTimeout(r,300));
if(toggle.nextElementSibling!==one('.monitorInput'))return 'monitor toggle placement';
toggle.click();
if(!await until(()=>document.body.dataset.qaMonitor==='closed'))return 'monitor still open';
// The child reports closed only after the owner signal has been cleared. Wait
// for the parent button to reflect that state before reopening; otherwise the
// close and reopen clicks can be coalesced into one signal update by Dioxus.
if(!await until(()=>toggle.getAttribute('aria-pressed')==='false'))return 'monitor owner close';
toggle.click();
if(!await until(()=>document.body.dataset.qaMonitor==='selfclosed'))return 'monitor self-close';
for(let i=0;i<300 && toggle.getAttribute('aria-pressed')==='true';i++)await new Promise(r=>setTimeout(r,60));
if(toggle.getAttribute('aria-pressed')!=='false'||one('textarea')?.value!=='lost')return 'monitor close';
if(window.saveForReopen){
 one('nav button:first-child').click();
 if(!await until(()=>one('.composer > textarea')?.value==='Offline note'))return 'initial draft';
 const pick=async node=>{const r=document.createRange();r.selectNodeContents(node);const s=getSelection();s.removeAllRanges();s.addRange(r);document.dispatchEvent(new Event('selectionchange'));const b=one('.quoteAction.shown');if(!b)return false;b.click();return true};
 const texts=[...document.querySelectorAll('.stream article .md,.stream article.mine > div')].filter(n=>n.textContent.trim()&&n.getBoundingClientRect().height);
 if(texts.length<2||!await pick(texts[0])||!await pick(texts[1])||document.querySelectorAll('.quoteItem').length!==2)return 'select two quotes '+texts.length;
 const original=one('.quotePair blockquote').textContent;const editor=one('.quoteItem textarea');editor.value='Edited reply';editor.dispatchEvent(new Event('input',{bubbles:true}));editor.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}));
 if(one('.quotePair textarea').value!=='Edited reply'||one('.composer > textarea').value!=='Offline note')return 'reply body isolation';if(one('.quotePair blockquote').textContent!==original||one('.quotePair blockquote').isContentEditable)return 'quote changed';
 one('.addImage').click();
 if(!await until(()=>one('.thumb img')?.naturalWidth>0&&!one('.addFile').disabled))return 'draft image';
 one('.addFile').click();
 if(!await until(()=>one('.filename')?.textContent.includes('Ghi chú')))return 'draft file';
}
return window.checkedVideo?'pass-video':'pass';
