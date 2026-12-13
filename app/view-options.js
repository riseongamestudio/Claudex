/* Shared compact display controls. Existing fields retain identity and listeners. */
(() => {
 'use strict';
 let sequence=0;
 window.createViewOptions=({host,title='Tùy chọn hiển thị',view,sort,direction,density,filters=[],count=null,parentLayer=''})=>{
  const make=(tag,text,className)=>{const node=document.createElement(tag);if(text!==undefined)node.textContent=text;if(className)node.className=className;return node;};
  const root=make('div',undefined,'view-options'),button=make('button',undefined,'view-options-filter'),label=make('span','Tùy chọn'),badge=make('span',undefined,'view-options-badge');
  root.setAttribute('role','toolbar');root.setAttribute('aria-label',title);button.type='button';button.setAttribute('aria-label',title);button.setAttribute('aria-haspopup','dialog');button.setAttribute('aria-expanded','false');badge.hidden=true;
  const icon=document.createElementNS('http://www.w3.org/2000/svg','svg');icon.setAttribute('viewBox','0 0 24 24');icon.setAttribute('fill','none');icon.setAttribute('stroke','currentColor');icon.setAttribute('stroke-width','1.6');icon.setAttribute('aria-hidden','true');const path=document.createElementNS('http://www.w3.org/2000/svg','path');path.setAttribute('d','M4 7h16M4 17h16M8 4v6M16 14v6');icon.append(path);button.append(icon,label,badge);
  const panel=make('dialog',undefined,'view-options-panel'),heading=make('div',undefined,'view-options-heading'),name=make('h2',title),closeButton=make('button','×','view-options-close'),displayBody=make('div',undefined,'view-options-display'),filterBody=make('div',undefined,'view-options-fields');
  const id='view-options-'+(++sequence);name.id=id;panel.id=id+'-panel';button.setAttribute('aria-controls',panel.id);if(parentLayer)panel.dataset.parentLayer=parentLayer;panel.setAttribute('aria-labelledby',id);closeButton.type='button';closeButton.setAttribute('aria-label','Đóng tùy chọn');heading.append(name,closeButton);panel.append(heading,displayBody,filterBody);document.body.append(panel);filterBody.append(...filters);
  for(const[node,key]of [[view,'view'],[sort,'sort'],[direction,'direction'],[density,'density']])if(node){if(node.tagName==='LABEL'){for(const child of [...node.childNodes])if(child.nodeType===3&&child.textContent.trim()){const caption=make('span',child.textContent);child.replaceWith(caption);}const field=node.querySelector('select');if(field&&!field.hasAttribute('aria-label'))field.setAttribute('aria-label',key==='view'?'Chế độ xem':node.querySelector('span')?.textContent.trim()||({sort:'Sắp xếp',density:'Mật độ'})[key]||'Tùy chọn');}node.classList.add('view-options-'+key);root.append(node);}
  root.append(button);if(count){count.classList.add('view-options-count');root.append(count);}host.append(root);
  const media=matchMedia('(max-width:760px)');let returnFocus=null,destroyed=false;
  const hide=()=>{if(!panel.open)return;if(typeof panel.close==='function')panel.close();else panel.removeAttribute('open');window.CockdexNavigation?.closeLayer('options',panel.id);button.setAttribute('aria-expanded','false');const target=returnFocus;returnFocus=null;if(target?.isConnected)target.focus({preventScroll:true});};
  const layout=()=>{if(destroyed)return;for(const node of [sort,direction,density]){if(!node||![root,displayBody].includes(node.parentNode))continue;const destination=media.matches?displayBody:root;if(node.parentNode!==destination){if(destination===root)root.insertBefore(node,button);else displayBody.append(node);}}};
  const position=()=>{
   if(!panel.open||media.matches)return;
   const inset=12,anchor=button.getBoundingClientRect();
   panel.style.maxHeight=Math.max(0,innerHeight-2*inset)+'px';
   const top=Math.max(inset,Math.min(anchor.bottom+8,innerHeight-panel.offsetHeight-inset));
   const left=Math.max(inset,Math.min(anchor.right-panel.offsetWidth,innerWidth-panel.offsetWidth-inset));
   panel.style.top=top+'px';panel.style.left=left+'px';
  };
  const open=()=>{
   if(panel.open)return;
   if(window.CockdexNavigation?.defer(open))return;
   if(window.CockdexNavigation&&!window.CockdexNavigation.openLayer('options',panel.id,parentLayer))return;
   layout();returnFocus=parentLayer?button:document.activeElement;
   panel.style.removeProperty('top');panel.style.removeProperty('left');panel.style.removeProperty('max-height');
   if(typeof panel.showModal==='function')panel.showModal();else panel.setAttribute('open','');
   position();button.setAttribute('aria-expanded','true');closeButton.focus({preventScroll:true});
  };
  button.onclick=open;closeButton.onclick=hide;panel.addEventListener('cancel',event=>{event.preventDefault();hide();});panel.addEventListener('close',()=>{button.setAttribute('aria-expanded','false');window.CockdexNavigation?.closeLayer('options',panel.id);});
  panel.addEventListener('click',event=>{if(event.target!==panel)return;const box=panel.getBoundingClientRect();if(event.clientX<box.left||event.clientX>box.right||event.clientY<box.top||event.clientY>box.bottom)hide();});
  panel.addEventListener('keydown',event=>{if(event.key==='Escape'){event.preventDefault();event.stopPropagation();hide();}else if(event.key==='Tab'){const nodes=[...panel.querySelectorAll('button:not(:disabled),select:not(:disabled),input:not(:disabled),textarea:not(:disabled),summary,[tabindex="0"]')].filter(node=>!node.hidden&&!node.closest('[hidden]')&&![...panel.querySelectorAll('details:not([open])')].some(details=>details.contains(node)&&node!==details.querySelector('summary')));const first=nodes[0],last=nodes.at(-1);if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}});
  let small=media.matches;
  const resize=()=>{if(small!==media.matches){small=media.matches;hide();layout();}else position();};
  media.addEventListener?.('change',resize);window.addEventListener('resize',resize);layout();
  return{root,panel,filterBody,displayBody,button,open,close:hide,setFilterCount(value){const next=String(value||'');if(badge.textContent!==next)badge.textContent=next;if(badge.hidden!==!value)badge.hidden=!value;},destroy(){hide();destroyed=true;media.removeEventListener?.('change',resize);window.removeEventListener('resize',resize);panel.remove();root.remove();}};
 };
})();
